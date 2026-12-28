fn main() {
    println!("cargo:rerun-if-changed=ui/icon.ico");
    tauri_winres::WindowsResource::new()
        .set_icon("ui/icon.ico")
        .set("FileDescription", "X 收藏助手")
        .set("ProductName", "XVault")
        .compile()
        .unwrap();
}
