use mynote_desktop::workbench_panels::{suggested_clip_filename, write_clip_export_file};

struct TestDir(std::path::PathBuf);

impl TestDir {
    fn new(prefix: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn suggested_clip_filename_maps_whitelisted_mimes_and_strips_traversal() {
    assert_eq!(
        suggested_clip_filename("01JABC_123", "image", "image/png"),
        Ok("mynote-clip-01JABC_123.png".to_string())
    );
    assert_eq!(
        suggested_clip_filename("01JABC", "image", "image/jpeg; charset=binary"),
        Ok("mynote-clip-01JABC.jpg".to_string())
    );
    assert_eq!(
        suggested_clip_filename("01JABC", "image", "image/webp"),
        Ok("mynote-clip-01JABC.webp".to_string())
    );
    assert_eq!(
        suggested_clip_filename("01JABC", "image", "image/gif"),
        Ok("mynote-clip-01JABC.gif".to_string())
    );
    assert_eq!(
        suggested_clip_filename("../../etc/passwd", "text", "text/plain"),
        Ok("mynote-clip-etcpasswd.txt".to_string())
    );
    assert_eq!(
        suggested_clip_filename("///", "text", "text/plain"),
        Ok("mynote-clip-clip.txt".to_string())
    );
    let long_id = "a".repeat(100);
    assert_eq!(
        suggested_clip_filename(&long_id, "text", "text/plain"),
        Ok(format!("mynote-clip-{}.txt", "a".repeat(64)))
    );
    assert!(suggested_clip_filename("evil", "image", "image/svg+xml").is_err());
    assert!(suggested_clip_filename("evil", "image", "IMAGE/PNG").is_err());
    assert!(suggested_clip_filename("evil", "image", "text/html").is_err());
    assert!(suggested_clip_filename("evil", "binary", "application/octet-stream").is_err());
}

#[test]
fn write_clip_export_file_validates_magic_bytes_rejects_svg_bypasses_and_cleans_tmp() {
    let dir = TestDir::new("mynote-clip-save-as-test");
    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let jpeg_bytes = b"\xFF\xD8\xFF\xE0\x00\x10JFIF";
    let webp_bytes = b"RIFF\x24\x00\x00\x00WEBPVP8 ";
    let gif_bytes = b"GIF89a\x01\x00\x01\x00";

    // Valid bitmap formats succeed, overwrite existing files, and enforce 0600 on Unix.
    let png_path = dir.path().join("saved.png");
    std::fs::write(&png_path, b"old-bytes").expect("seed existing");
    write_clip_export_file(&png_path, true, "image/png", png_bytes).expect("save png");
    assert_eq!(std::fs::read(&png_path).expect("read png"), png_bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&png_path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "exported clip file should be owner-only on Unix");
    }

    let jpg_path = dir.path().join("saved.jpg");
    write_clip_export_file(&jpg_path, true, "image/jpeg", jpeg_bytes).expect("save jpeg");
    assert_eq!(std::fs::read(&jpg_path).expect("read jpeg"), jpeg_bytes);

    let webp_path = dir.path().join("saved.webp");
    write_clip_export_file(&webp_path, true, "image/webp", webp_bytes).expect("save webp");
    assert_eq!(std::fs::read(&webp_path).expect("read webp"), webp_bytes);

    let gif_path = dir.path().join("saved.gif");
    write_clip_export_file(&gif_path, true, "image/gif", gif_bytes).expect("save gif");
    assert_eq!(std::fs::read(&gif_path).expect("read gif"), gif_bytes);

    let txt_path = dir.path().join("saved.txt");
    write_clip_export_file(&txt_path, false, "text/plain; charset=utf-8", b"hello clip").expect("save text");
    assert_eq!(std::fs::read(&txt_path).expect("read text"), b"hello clip");

    // Relative filename with empty parent resolves to ".".
    let rel_name = format!(
        "mynote-clip-rel-{}-{}.txt",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let rel_path = std::path::Path::new(&rel_name);
    let rel_res = write_clip_export_file(rel_path, false, "text/plain", b"rel");
    let _ = std::fs::remove_file(rel_path);
    rel_res.expect("relative path save");

    // Reject SVG bypasses, empty payloads, HTML, uppercase MIME, and format mismatches.
    let mut padded_svg = vec![b' '; 600];
    padded_svg.extend_from_slice(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
    let rejected: [(&str, &str, &[u8]); 10] = [
        ("empty.png", "image/png", b""),
        (
            "plain-svg.png",
            "image/png",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        ),
        (
            "bom-svg.png",
            "image/png",
            b"\xef\xbb\xbf<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        ),
        (
            "bom-xml-svg.png",
            "image/png",
            b"\xef\xbb\xbf<?xml version=\"1.0\"?><svg></svg>",
        ),
        (
            "doctype-svg.png",
            "image/png",
            b"<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\"><svg></svg>",
        ),
        (
            "comment-svg.png",
            "image/png",
            b"<!-- comment --><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        ),
        ("padded-svg.png", "image/png", &padded_svg),
        (
            "html.png",
            "image/png",
            b"<!doctype html><script>alert(1)</script>",
        ),
        ("svg-mime.svg", "image/svg+xml", png_bytes),
        ("mismatch.png", "image/png", gif_bytes),
    ];
    for (name, mime, payload) in rejected {
        let path = dir.path().join(name);
        assert!(
            write_clip_export_file(&path, true, mime, payload).is_err(),
            "expected refusal for {name} ({mime})"
        );
        assert!(!path.exists(), "must not create {name}");
    }
    assert!(write_clip_export_file(&dir.path().join("upper.png"), true, "IMAGE/PNG", png_bytes).is_err());

    // Saving onto an existing directory fails cleanly and leaves zero .tmp files behind.
    assert!(write_clip_export_file(dir.path(), false, "text/plain", b"nope").is_err());

    let leftover: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read_dir")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert!(leftover.is_empty(), "leftover tmp files: {leftover:?}");
}
