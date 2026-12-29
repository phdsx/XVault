use super::*;
use reqwest::blocking::Client;
use wry::http::header::{CONTENT_RANGE, RANGE};
const CHUNK: u64 = 2 * 1024 * 1024;

fn bounds(header: Option<&str>) -> Result<(u64, u64)> {
    let range = header
        .unwrap_or("bytes=0-")
        .strip_prefix("bytes=")
        .context("invalid range")?;
    let (a, b) = range.split_once('-').context("invalid boundary")?;
    let start: u64 = a.parse()?;
    let limit = start.saturating_add(CHUNK - 1);
    let end = if b.is_empty() {
        limit
    } else {
        b.parse::<u64>()?.min(limit)
    };
    ensure!(end >= start, "bad range");
    Ok((start, end))
}

pub fn video(db: &Db, client: &Client, req: &Request<Vec<u8>>) -> Result<Response<Vec<u8>>> {
    let key = req
        .uri()
        .path()
        .strip_prefix("/stream/")
        .context("无效地址")?;
    let data: String =
        db.lock()
            .unwrap()
            .query_row("SELECT item FROM media WHERE k=?", [key], |r| r.get(0))?;
    let m: Item = serde_json::from_str(&data)?;
    ensure!(
        matches!(m.kind.as_str(), "video" | "gif") && valid_url(&m.url, true),
        "无效的视频地址"
    );
    let (start, end) = bounds(req.headers().get(RANGE).and_then(|v| v.to_str().ok()))?;
    let upstream = client
        .get(&m.url)
        .header(RANGE, format!("bytes={start}-{end}"))
        .timeout(Duration::from_secs(40))
        .send()?;
    let status = upstream.status().as_u16();
    ensure!(matches!(status, 200 | 206), "HTTP {status}");
    let size = upstream.content_length();
    let total = if status == 206 {
        let h = upstream
            .headers()
            .get(CONTENT_RANGE)
            .context("no range")?
            .to_str()?;
        let (offsets, n) = h
            .strip_prefix("bytes ")
            .and_then(|s| s.split_once('/'))
            .context("bad content range")?;
        ensure!(
            offsets
                .split_once('-')
                .context("no offset")?
                .0
                .parse::<u64>()?
                == start,
            "wrong offset"
        );
        n.parse::<u64>()?
    } else {
        ensure!(start == 0, "服务器未支持跳转");
        size.context("缺少文件大小")?
    };
    ensure!(total > start, "文件大小无效");
    let count = (end - start + 1).min(total - start);
    let mut bytes = Vec::with_capacity(count as usize);
    upstream.take(count).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == count, "传输中断");
    Ok(Response::builder()
        .status(206)
        .header("Content-Type", "video/mp4")
        .header("Accept-Ranges", "bytes")
        .header("Content-Length", count)
        .header(
            CONTENT_RANGE,
            format!("bytes {start}-{}/{total}", start + count - 1),
        )
        .header("Cache-Control", "no-store")
        .body(bytes)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        assert_eq!(bounds(Some("bytes=0-")).unwrap(), (0, CHUNK - 1));
        assert_eq!(
            bounds(Some("bytes=3200000-3200100")).unwrap(),
            (3200000, 3200100)
        );
        assert!(bounds(Some("bytes=20-10")).is_err());
    }
}
