//! End-to-end tests for indexing, move detection, thumbnails and import —
//! exercised through `Core` exactly as the app uses it, minus the UI.

use lumen_lib::importer::{run_copy_import, ImportRequest};
use lumen_lib::scanner::Job;
use lumen_lib::{Core, Emit};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn write_jpeg(path: &Path, shade: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(640, 480, |x, y| image::Rgb([shade, (x % 256) as u8, (y % 256) as u8]))
        .save(path)
        .unwrap();
}

fn core(tmp: &Path) -> Arc<Core> {
    let emit: Emit = Arc::new(|_, _| {});
    Core::new(&tmp.join("config"), &tmp.join("data"), emit).unwrap()
}

fn count(core: &Core, sql: &str) -> i64 {
    core.db.lock().query_row(sql, [], |r| r.get(0)).unwrap()
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(30), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn scan(core: &Core, root_id: i64) {
    // Scan requests are processed in order on the indexer thread; wait for
    // the run we start to finish.
    core.scan_status.lock().unwrap().phase = "queued".into();
    core.index_tx.send(Job::ScanRoot(root_id)).unwrap();
    wait_until("scan", || {
        let s = core.scan_status.lock().unwrap();
        !s.running && s.phase == "Up to date"
    });
}

#[test]
fn scan_update_move_delete_and_import() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("Pictures");
    write_jpeg(&lib.join("2020/IMG_20200102_030405.jpg"), 10);
    write_jpeg(&lib.join("2021/a.jpg"), 20);
    write_jpeg(&lib.join(".hidden/skip.jpg"), 30);
    std::fs::write(lib.join("notes.txt"), "not media").unwrap();

    let core = core(tmp.path());
    core.db.lock().execute("INSERT INTO roots(path, added_at) VALUES (?, 0)", [lib.to_str().unwrap()]).unwrap();

    scan(&core, 1);
    assert_eq!(count(&core, "SELECT count(*) FROM media"), 2, "hidden dirs and non-media skipped");
    let (src, taken): (String, i64) = core
        .db
        .lock()
        .query_row("SELECT date_source, taken_at FROM media WHERE filename LIKE 'IMG_%'", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(src, "filename");
    assert_eq!(
        taken,
        chrono::NaiveDate::from_ymd_opt(2020, 1, 2).unwrap().and_hms_opt(3, 4, 5).unwrap().and_utc().timestamp()
    );

    // Thumbnails get generated in the background.
    wait_until("thumbnails", || count(&core, "SELECT count(*) FROM media WHERE thumb_state = 1") == 2);

    // Tag a file, then move it: the row (and its tag) must survive.
    let id: i64 = core.db.lock().query_row("SELECT id FROM media WHERE filename = 'a.jpg'", [], |r| r.get(0)).unwrap();
    core.db.lock().execute("INSERT INTO tags(name) VALUES ('beach')", []).unwrap();
    core.db.lock().execute("INSERT INTO media_tags VALUES (?, 1)", [id]).unwrap();
    std::fs::create_dir_all(lib.join("moved")).unwrap();
    std::fs::rename(lib.join("2021/a.jpg"), lib.join("moved/a.jpg")).unwrap();
    scan(&core, 1);
    let (moved_id, path): (i64, String) = core
        .db
        .lock()
        .query_row("SELECT id, path FROM media WHERE filename = 'a.jpg'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(moved_id, id);
    assert!(path.ends_with("moved/a.jpg"));
    assert_eq!(count(&core, "SELECT count(*) FROM media_tags"), 1);

    // Unchanged files are not re-processed.
    scan(&core, 1);
    let st = core.scan_status.lock().unwrap().clone();
    assert_eq!((st.added, st.updated, st.removed), (0, 0, 0));

    // Deleted files disappear from the index.
    std::fs::remove_file(lib.join("moved/a.jpg")).unwrap();
    scan(&core, 1);
    assert_eq!(count(&core, "SELECT count(*) FROM media"), 1);

    // Import from a "card": copies into %Y/%m/%d, skips the duplicate.
    let card = tmp.path().join("card/DCIM/100CANON");
    write_jpeg(&card.join("IMG_20190310_101010.jpg"), 99);
    std::fs::copy(lib.join("2020/IMG_20200102_030405.jpg"), card.join("dupe.jpg")).unwrap();
    let req = ImportRequest {
        sources: vec![tmp.path().join("card").to_string_lossy().into()],
        root_id: Some(1),
        template: "%Y/%m/%d".into(),
        mode: "copy".into(),
        skip_duplicates: true,
    };
    run_copy_import(&core, &req, &lib);
    let st = core.import_status.lock().unwrap().clone();
    assert_eq!((st.copied, st.duplicates, st.failed), (1, 1, 0), "{st:?}");
    assert!(lib.join("2019/03/10/IMG_20190310_101010.jpg").is_file());
    wait_until("imported file indexed", || count(&core, "SELECT count(*) FROM media") == 2);

    // Re-importing the same card copies nothing.
    run_copy_import(&core, &req, &lib);
    assert_eq!(core.import_status.lock().unwrap().copied, 0);
}

/// 320 KiB file whose first and last 64 KiB (and size) are identical for every
/// `middle`, so all variants share a quick hash but differ in content.
fn near_duplicate(path: &Path, middle: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut data = vec![7u8; 64 * 1024];
    data.extend(std::iter::repeat_n(middle, 192 * 1024));
    data.extend(std::iter::repeat_n(9u8, 64 * 1024));
    std::fs::write(path, data).unwrap();
}

fn id_of(core: &Core, filename: &str) -> i64 {
    core.db.lock().query_row("SELECT id FROM media WHERE filename = ?", [filename], |r| r.get(0)).unwrap()
}

#[test]
fn quick_hash_collisions_are_confirmed_by_full_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let lib = tmp.path().join("Pictures");
    near_duplicate(&lib.join("a.jpg"), 1);
    near_duplicate(&lib.join("b.jpg"), 2); // same quick hash as a, different content
    near_duplicate(&lib.join("copy-of-a.jpg"), 1); // true duplicate of a

    let core = core(tmp.path());
    core.db.lock().execute("INSERT INTO roots(path, added_at) VALUES (?, 0)", [lib.to_str().unwrap()]).unwrap();
    scan(&core, 1);

    assert_eq!(count(&core, "SELECT count(DISTINCT hash) FROM media"), 1, "fixture must collide on quick hash");
    assert_eq!(count(&core, "SELECT count(*) FROM media WHERE full_hash IS NOT NULL"), 3);
    let dup_filter = lumen_lib::db::Filter { duplicates: true, ..Default::default() };
    let (sql, params) = dup_filter.to_sql();
    let dup_names: Vec<String> = {
        let conn = core.db.lock();
        let mut st = conn.prepare(&format!("SELECT filename FROM media m {sql} ORDER BY filename")).unwrap();
        st.query_map(rusqlite::params_from_iter(params), |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(dup_names, ["a.jpg", "copy-of-a.jpg"], "b.jpg only shares a quick hash");

    // Import: a new near-duplicate is copied; exact copies (of the library, or of
    // a file earlier in the same import) are skipped.
    let card = tmp.path().join("card");
    near_duplicate(&card.join("1-new.jpg"), 3);
    near_duplicate(&card.join("2-same-as-new.jpg"), 3);
    near_duplicate(&card.join("3-same-as-b.jpg"), 2);
    let req = ImportRequest {
        sources: vec![card.to_string_lossy().into()],
        root_id: Some(1),
        template: "imported".into(),
        mode: "copy".into(),
        skip_duplicates: true,
    };
    run_copy_import(&core, &req, &lib);
    let st = core.import_status.lock().unwrap().clone();
    assert_eq!((st.copied, st.duplicates, st.failed), (1, 2, 0), "{st:?}");
    wait_until("imported file indexed", || count(&core, "SELECT count(*) FROM media") == 4);

    // Move detection must not adopt a vanished row whose verified content differs.
    let old_b = id_of(&core, "b.jpg");
    std::fs::remove_file(lib.join("b.jpg")).unwrap();
    near_duplicate(&lib.join("c.jpg"), 4);
    scan(&core, 1);
    assert_ne!(id_of(&core, "c.jpg"), old_b, "different content is a new file, not a move");
    assert_eq!(count(&core, &format!("SELECT count(*) FROM media WHERE id = {old_b}")), 0);
}
