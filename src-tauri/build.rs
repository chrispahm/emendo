fn main() {
    // Keep the repository light for the first MVP while still satisfying Tauri's
    // compile-time icon lookup. Packaging can replace this with the real brand icon.
    let icon_dir = std::path::Path::new("icons");
    std::fs::create_dir_all(icon_dir).expect("create Tauri icon directory");
    let icon = [
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 99, 96, 0, 2, 0, 0, 5, 0,
        1, 122, 94, 171, 63, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let icon_path = icon_dir.join("icon.png");
    std::fs::write(icon_path, icon).expect("write placeholder Tauri icon");
    tauri_build::build()
}
