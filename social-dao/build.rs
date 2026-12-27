use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=src/migrations");
    let mut entries = Vec::new();
    for file in fs::read_dir("src/migrations").unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        let (number, label) = name.split_once('_').expect("迁移文件缺少编号");
        let version = number.parse::<usize>().expect("迁移版本必须为数字");
        assert!(
            file.file_type().unwrap().is_file()
                && name.ends_with(".sql")
                && number == format!("{version:03}")
                && label.len() > 4
                && label[..label.len() - 4]
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
            "非法迁移：{name}"
        );
        entries.push((version, name));
    }
    entries.sort();
    assert!(!entries.is_empty(), "缺少数据库迁移");
    // Embed data rather than generated Rust. NUL cannot occur in SQLite scripts.
    let mut bundle = String::new();
    for (index, (version, name)) in entries.iter().enumerate() {
        assert_eq!(*version, index + 1, "迁移版本重复或不连续：{name}");
        let sql = fs::read_to_string(PathBuf::from("src/migrations").join(name)).unwrap();
        assert!(!sql.contains('\0'), "非法迁移内容：{name}");
        bundle.push_str(&format!("{name}\n{sql}\0"));
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("migrations.bundle"),
        bundle,
    )
    .unwrap();
}
