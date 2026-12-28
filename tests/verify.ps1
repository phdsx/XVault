$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    New-Item -ItemType Directory -Force target | Out-Null
    foreach ($ext in 'jpg','png','mp4') {
        ffmpeg -loglevel error -f lavfi -i color=blue:s=320x240 -frames:v 1 -y "target/title.$ext"
        if ($LASTEXITCODE) { throw 'Fixture creation failed' }
    }
    node tests/sync.cjs
    if ($LASTEXITCODE) { throw 'Sync tests failed' }
    cargo test --locked --release --offline
    if ($LASTEXITCODE) { throw 'Rust tests failed' }
    ffprobe -v error -show_entries format_tags=title target/title.mp4
} finally {
    Pop-Location
}
