//! State-transition tests for `unregister_template`.
//!
//! A logical template owns two pieces of registry state: its compiled
//! [`Template`] and, while dev mode is enabled, the reloadable source it was
//! registered from. Unregistering must end both atomically. These tests drive
//! only the public `Registry` API and assert either the rendered output or the
//! original error variant and message on every path.
#![cfg(feature = "dir_source")]

use std::fs;
use std::sync::{Arc, Barrier, Mutex};
use std::thread;

use handlebars::{DirectorySourceOptions, Handlebars, RenderErrorReason};
use serde_json::json;
use tempfile::tempdir;

fn assert_template_not_found(result: &Result<String, handlebars::RenderError>, name: &str) {
    match result {
        Ok(output) => panic!(
            "template {:?} was unregistered, expected not-found error but got {:?}",
            name, output
        ),
        Err(err) => {
            assert!(
                matches!(err.reason(), RenderErrorReason::TemplateNotFound(missing) if missing == name),
                "expected TemplateNotFound({:?}) but got: {}",
                name,
                err
            );
            assert_eq!(err.to_string(), format!("Template not found {name}"));
        }
    }
}

fn assert_partial_not_found(result: &Result<String, handlebars::RenderError>, name: &str) {
    match result {
        Ok(output) => panic!(
            "partial {:?} was unregistered, expected not-found error but got {:?}",
            name, output
        ),
        Err(err) => {
            assert!(
                matches!(err.reason(), RenderErrorReason::PartialNotFound(missing) if missing == name),
                "expected PartialNotFound({:?}) but got: {}",
                name,
                err
            );
            assert!(
                err.to_string()
                    .contains(&format!("Partial not found {name}")),
                "error text must preserve the original PartialNotFound message: {err}"
            );
        }
    }
}

#[test]
fn test_unregister_string_source_in_dev_mode() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "old-v");

    reg.unregister_template("t1");
    assert!(!reg.has_template("t1"));
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_unregister_string_source_in_normal_mode() {
    let mut reg = Handlebars::new();
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    reg.unregister_template("t1");
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_unregister_partial_string_source_in_dev_mode() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_partial("p1", "old-partial").unwrap();
    reg.register_template_string("page", "[{{> p1}}]").unwrap();
    assert_eq!(reg.render("page", &()).unwrap(), "[old-partial]");

    reg.unregister_template("p1");
    let result = reg.render("page", &());
    assert_partial_not_found(&result, "p1");
}

#[test]
fn test_dev_mode_toggle_then_unregister_clears_compiled_state() {
    let mut reg = Handlebars::new();
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    assert!(reg.has_template("t1"));
    reg.set_dev_mode(true);

    reg.unregister_template("t1");
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_unregister_while_dev_mode_enabled_then_disable_stays_gone() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    reg.unregister_template("t1");
    reg.set_dev_mode(false);

    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_double_unregister_is_idempotent_in_dev_mode() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    reg.unregister_template("t1");
    reg.unregister_template("t1");
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_reregister_same_name_string_is_unique_source_after_unregister() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_string("t1", "old-{{this}}").unwrap();
    reg.unregister_template("t1");

    reg.register_template_string("t1", "new-{{this}}").unwrap();
    for _ in 0..3 {
        assert_eq!(reg.render("t1", &json!("v")).unwrap(), "new-v");
    }
}

#[test]
fn test_unregister_file_source_dev_mode_does_not_revive() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "old-file-v");

    reg.unregister_template("t1");
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");

    // The stale file must not come back even when its content changes.
    fs::write(&path, "changed-file-{{this}}").unwrap();
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_unregister_file_source_normal_mode() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.register_template_file("t1", &path).unwrap();
    reg.unregister_template("t1");
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_dev_mode_file_reload_still_works_after_unregistering_neighbor() {
    let dir = tempdir().unwrap();
    let path1 = dir.path().join("t1.hbs");
    let path2 = dir.path().join("t2.hbs");
    fs::write(&path1, "one-{{this}}").unwrap();
    fs::write(&path2, "two-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path1).unwrap();
    reg.register_template_file("t2", &path2).unwrap();
    reg.unregister_template("t1");

    fs::write(&path2, "two-reloaded-{{this}}").unwrap();
    assert_eq!(reg.render("t2", &json!("v")).unwrap(), "two-reloaded-v");
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");
}

#[test]
fn test_unregister_file_source_then_recreate_file_stays_gone() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();
    reg.unregister_template("t1");

    fs::remove_file(&path).unwrap();
    fs::write(&path, "recreated-file-{{this}}").unwrap();
    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_reregister_file_then_string_is_unique_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "file-old-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "file-old-v");

    reg.unregister_template("t1");
    fs::write(&path, "file-changed-{{this}}").unwrap();
    reg.register_template_string("t1", "string-new-{{this}}")
        .unwrap();
    for _ in 0..3 {
        assert_eq!(reg.render("t1", &json!("v")).unwrap(), "string-new-v");
    }
}

#[test]
fn test_reregister_string_then_file_is_unique_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_string("t1", "string-{{this}}")
        .unwrap();
    reg.unregister_template("t1");

    reg.register_template_file("t1", &path).unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "file-v");

    fs::write(&path, "file-reloaded-{{this}}").unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "file-reloaded-v");
}

#[test]
fn test_unregister_directory_source_dev_mode_does_not_revive() {
    let dir = tempdir().unwrap();
    let nested = dir.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let path1 = dir.path().join("t1.hbs");
    let path2 = dir.path().join("t2.hbs");
    let path3 = nested.join("t3.hbs");
    fs::write(&path1, "dir-one-{{this}}").unwrap();
    fs::write(&path2, "dir-two-{{this}}").unwrap();
    fs::write(&path3, "dir-three-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_templates_directory(dir.path(), DirectorySourceOptions::default())
        .unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "dir-one-v");
    assert_eq!(reg.render("nested/t3", &json!("v")).unwrap(), "dir-three-v");

    reg.unregister_template("t1");
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");

    fs::write(&path1, "dir-one-changed-{{this}}").unwrap();
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");

    // Neighbor templates, including nested ones, remain reloadable.
    fs::write(&path2, "dir-two-reloaded-{{this}}").unwrap();
    assert_eq!(reg.render("t2", &json!("v")).unwrap(), "dir-two-reloaded-v");
    assert_eq!(reg.render("nested/t3", &json!("v")).unwrap(), "dir-three-v");
}

#[test]
fn test_unregister_directory_source_file_recreated_stays_gone() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "dir-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_templates_directory(dir.path(), DirectorySourceOptions::default())
        .unwrap();
    reg.unregister_template("t1");

    fs::remove_file(&path).unwrap();
    fs::write(&path, "dir-file-recreated-{{this}}").unwrap();
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");
}

#[test]
fn test_unregister_directory_source_then_reregister_string() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "dir-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_templates_directory(dir.path(), DirectorySourceOptions::default())
        .unwrap();
    reg.unregister_template("t1");
    fs::write(&path, "dir-file-changed-{{this}}").unwrap();

    reg.register_template_string("t1", "replacement-{{this}}")
        .unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "replacement-v");
}

#[test]
fn test_unregister_only_target_keeps_partials_templates_and_helpers() {
    use handlebars::*;

    fn shout_helper(
        h: &Helper,
        _: &Handlebars,
        _: &Context,
        _: &mut RenderContext,
        out: &mut dyn Output,
    ) -> HelperResult {
        let value = h.param(0).unwrap().render();
        out.write(&value.to_uppercase())?;
        Ok(())
    }

    let dir = tempdir().unwrap();
    let partial_path = dir.path().join("shared.hbs");
    fs::write(&partial_path, "partial-content").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_helper("shout", Box::new(shout_helper));
    reg.register_template_file("shared", &partial_path).unwrap();
    reg.register_template_string("victim", "victim-{{this}}")
        .unwrap();
    reg.register_template_string("neighbor", "[{{> shared}}|{{shout this}}]")
        .unwrap();

    reg.unregister_template("victim");
    assert_template_not_found(&reg.render("victim", &json!("hi")), "victim");

    assert_eq!(
        reg.render("neighbor", &json!("hi")).unwrap(),
        "[partial-content|HI]"
    );

    fs::write(&partial_path, "partial-reloaded").unwrap();
    assert_eq!(
        reg.render("neighbor", &json!("hi")).unwrap(),
        "[partial-reloaded|HI]"
    );
}

#[test]
fn test_unregister_partial_keeps_other_partial_in_dev_mode() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_partial("p1", "partial-one").unwrap();
    reg.register_partial("p2", "partial-two").unwrap();
    reg.register_template_string("page1", "[{{> p1}}]").unwrap();
    reg.register_template_string("page2", "[{{> p2}}]").unwrap();

    reg.unregister_template("p1");
    assert_partial_not_found(&reg.render("page1", &()), "p1");
    assert_eq!(reg.render("page2", &()).unwrap(), "[partial-two]");
}

#[test]
fn test_concurrent_renders_around_unregister_and_reregister() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();

    let registry = Arc::new(Mutex::new(reg));
    let start = Arc::new(Barrier::new(2));
    let unregistered = Arc::new(Barrier::new(2));
    let reregistered = Arc::new(Barrier::new(2));

    let registry_renderer = Arc::clone(&registry);
    let start_renderer = Arc::clone(&start);
    let unregistered_renderer = Arc::clone(&unregistered);
    let reregistered_renderer = Arc::clone(&reregistered);
    let renderer = thread::spawn(move || {
        start_renderer.wait();

        // While the other thread is still about to unregister, renders must
        // only ever observe the complete old content.
        for _ in 0..32 {
            let output = registry_renderer.lock().unwrap().render("t1", &json!("v"));
            match output {
                Ok(text) => assert_eq!(text, "old-v"),
                Err(_) => break,
            }
        }

        unregistered_renderer.wait();
        // Unregister is complete: no error other than the original
        // TemplateNotFound and no revival of the old content.
        for _ in 0..32 {
            let result = registry_renderer.lock().unwrap().render("t1", &json!("v"));
            assert_template_not_found(&result, "t1");
        }

        reregistered_renderer.wait();
        // The new file source is now the only source: never a mix with old.
        for _ in 0..32 {
            let result = registry_renderer.lock().unwrap().render("t1", &json!("v"));
            assert_eq!(result.unwrap(), "new-v");
        }
    });

    start.wait();
    {
        let mut guard = registry.lock().unwrap();
        guard.unregister_template("t1");
    }
    unregistered.wait();
    // Keep hammering renders from this thread too; the missing state must be
    // stable before the replacement is installed.
    for _ in 0..16 {
        let result = registry.lock().unwrap().render("t1", &json!("v"));
        assert_template_not_found(&result, "t1");
    }
    fs::write(&path, "new-{{this}}").unwrap();
    {
        let mut guard = registry.lock().unwrap();
        guard.register_template_file("t1", &path).unwrap();
    }
    reregistered.wait();

    renderer.join().unwrap();
    assert_eq!(
        registry.lock().unwrap().render("t1", &json!("v")).unwrap(),
        "new-v"
    );
}

#[test]
fn test_concurrent_partial_unregister_never_shows_half_state() {
    let dir = tempdir().unwrap();
    let partial_path = dir.path().join("p.hbs");
    fs::write(&partial_path, "OLD").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("p", &partial_path).unwrap();
    reg.register_template_string("page", "head-{{> p}}-tail")
        .unwrap();

    let registry = Arc::new(Mutex::new(reg));
    let start = Arc::new(Barrier::new(2));
    let unregistered = Arc::new(Barrier::new(2));

    let registry_renderer = Arc::clone(&registry);
    let start_renderer = Arc::clone(&start);
    let unregistered_renderer = Arc::clone(&unregistered);
    let renderer = thread::spawn(move || {
        start_renderer.wait();
        for _ in 0..32 {
            let result = registry_renderer.lock().unwrap().render("page", &());
            match result {
                Ok(text) => assert_eq!(text, "head-OLD-tail"),
                Err(_) => break,
            }
        }
        unregistered_renderer.wait();
        for _ in 0..32 {
            let result = registry_renderer.lock().unwrap().render("page", &());
            assert_partial_not_found(&result, "p");
        }
    });

    start.wait();
    {
        let mut guard = registry.lock().unwrap();
        guard.unregister_template("p");
    }
    // A replaced file on disk must not leak in through a stale source.
    fs::write(&partial_path, "NEW").unwrap();
    unregistered.wait();
    renderer.join().unwrap();

    let result = registry.lock().unwrap().render("page", &());
    assert_partial_not_found(&result, "p");
}

#[test]
fn test_unregister_file_source_survives_timestamp_change() {
    use std::fs::File;
    use std::time::{Duration, SystemTime};

    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();
    reg.unregister_template("t1");

    // Touch the file with a future mtime but leave the content unchanged.
    let future = SystemTime::now() + Duration::from_secs(60);
    let times = std::fs::FileTimes::new()
        .set_accessed(future)
        .set_modified(future);
    File::open(&path).unwrap().set_times(times).unwrap();

    let result = reg.render("t1", &json!("v"));
    assert_template_not_found(&result, "t1");
}

#[test]
fn test_unregister_while_dev_mode_disabled_then_reenabled_no_revival() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t1.hbs");
    fs::write(&path, "old-file-{{this}}").unwrap();

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t1", &path).unwrap();
    assert_eq!(reg.render("t1", &json!("v")).unwrap(), "old-file-v");

    // Disabling dev mode drops reloadable sources by contract; unregister while
    // disabled must still remove the compiled state, and re-enabling afterwards
    // must never bring anything back.
    reg.set_dev_mode(false);
    reg.unregister_template("t1");
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");
    reg.set_dev_mode(true);
    assert_template_not_found(&reg.render("t1", &json!("v")), "t1");
}
