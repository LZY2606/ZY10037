//! State-transition tests for `Registry::unregister_template`, expressed
//! purely through the public API of `Registry` (`Handlebars`).
//!
//! A logical template is owned by the registry as a pair: the compiled
//! template plus (in dev mode) its reloadable source. Unregistering must end
//! both atomically, and re-registering a name from a different source kind
//! must make the new source the only one.

use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::SystemTime;

use handlebars::{
    Context, Handlebars, Helper, Output, RenderContext, RenderError, RenderErrorReason,
};
use tempfile::tempdir;

fn write_file(path: &std::path::Path, content: &str) {
    let mut file = fs::File::create(path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
    file.flush().unwrap();
}

fn assert_template_not_found(err: &RenderError, name: &str) {
    assert!(
        matches!(err.reason(), RenderErrorReason::TemplateNotFound(n) if n.as_str() == name),
        "expected TemplateNotFound for `{name}`, got {err:?}"
    );
    assert_eq!(err.to_string(), format!("Template not found {name}"));
}

#[test]
fn dev_mode_unregister_string_template() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);

    reg.register_template_string("t", "hello").unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "hello");

    reg.unregister_template("t");
    assert!(!reg.has_template("t"));
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
}

#[test]
fn normal_mode_unregister_string_template() {
    let mut reg = Handlebars::new();

    reg.register_template_string("t", "hello").unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "hello");

    reg.unregister_template("t");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
}

#[test]
fn normal_mode_unregister_file_template() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t.hbs");
    write_file(&path, "from-file");

    let mut reg = Handlebars::new();
    reg.register_template_file("t", &path).unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "from-file");

    reg.unregister_template("t");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
}

#[test]
fn dev_mode_unregister_file_template_ends_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t.hbs");
    write_file(&path, "v1");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t", &path).unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "v1");

    // dev-mode auto reload still works while the template is registered
    write_file(&path, "v2");
    assert_eq!(reg.render("t", &()).unwrap(), "v2");

    reg.unregister_template("t");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");

    // rewriting the source file (content and mtime) must not resurrect it
    write_file(&path, "v3-zombie");
    fs::File::open(&path)
        .unwrap()
        .set_modified(SystemTime::now())
        .unwrap();
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");

    // deleting and recreating the source file must not resurrect it either
    fs::remove_file(&path).unwrap();
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
    write_file(&path, "v4-zombie");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
}

#[test]
fn dev_mode_toggle_around_unregister() {
    // unregister while dev mode is on, then switch dev mode off
    {
        let dir = tempdir().unwrap();
        let path = dir.path().join("t.hbs");
        write_file(&path, "file-body");

        let mut reg = Handlebars::new();
        reg.set_dev_mode(true);
        reg.register_template_file("t", &path).unwrap();
        reg.unregister_template("t");
        reg.set_dev_mode(false);
        assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
    }

    // switch dev mode off (clearing sources), then unregister
    {
        let dir = tempdir().unwrap();
        let path = dir.path().join("t.hbs");
        write_file(&path, "file-body");

        let mut reg = Handlebars::new();
        reg.set_dev_mode(true);
        reg.register_template_file("t", &path).unwrap();
        reg.set_dev_mode(false);
        reg.unregister_template("t");
        assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
    }

    // registered in normal mode, dev mode enabled afterwards, then unregistered
    {
        let dir = tempdir().unwrap();
        let path = dir.path().join("t.hbs");
        write_file(&path, "file-body");

        let mut reg = Handlebars::new();
        reg.register_template_file("t", &path).unwrap();
        reg.set_dev_mode(true);
        reg.unregister_template("t");
        assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");
    }
}

#[test]
fn reregister_same_name_from_another_source() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t.hbs");
    write_file(&path, "file-v1");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);

    // file source first, then a string registration under the same name:
    // the string becomes the only source of truth
    reg.register_template_file("t", &path).unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "file-v1");

    reg.register_template_string("t", "string-v2").unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "string-v2");

    // the stale file source must not override the string registration
    write_file(&path, "file-v3-zombie");
    assert_eq!(reg.render("t", &()).unwrap(), "string-v2");

    // unregister, then re-register from the file again: the file source is
    // the only one now
    reg.unregister_template("t");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");

    reg.register_template_file("t", &path).unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "file-v3-zombie");

    write_file(&path, "file-v4");
    assert_eq!(reg.render("t", &()).unwrap(), "file-v4");

    // and back to a string registration once more
    reg.register_template_string("t", "string-v5").unwrap();
    assert_eq!(reg.render("t", &()).unwrap(), "string-v5");
    write_file(&path, "file-v6-zombie");
    assert_eq!(reg.render("t", &()).unwrap(), "string-v5");
}

#[test]
fn double_unregister_is_harmless() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("t.hbs");
    write_file(&path, "body");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("t", &path).unwrap();

    reg.unregister_template("t");
    reg.unregister_template("t");
    assert_template_not_found(&reg.render("t", &()).unwrap_err(), "t");

    // unregistering a name that was never registered is also a no-op
    reg.unregister_template("never-registered");
    assert_template_not_found(&reg.render("never-registered", &()).unwrap_err(), "never-registered");
}

#[test]
fn unregister_removes_only_target_among_templates_partials_and_helpers() {
    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);

    reg.register_template_string("target", "TARGET").unwrap();
    reg.register_template_string("page", "{{> frag}} {{shout}}").unwrap();
    reg.register_partial("frag", "FRAG").unwrap();
    reg.register_helper(
        "shout",
        Box::new(
            |_: &Helper<'_>,
             _: &Handlebars<'_>,
             _: &Context,
             _: &mut RenderContext<'_, '_>,
             out: &mut dyn Output|
             -> Result<(), RenderError> {
                out.write("HELPED")?;
                Ok(())
            },
        ),
    );

    assert_eq!(reg.render("page", &()).unwrap(), "FRAG HELPED");

    reg.unregister_template("target");
    assert_template_not_found(&reg.render("target", &()).unwrap_err(), "target");

    // the neighbouring template, its partial and the helper are untouched
    assert!(reg.has_template("page"));
    assert!(reg.has_template("frag"));
    assert_eq!(reg.render("page", &()).unwrap(), "FRAG HELPED");

    // removing the partial only breaks the partial include, nothing else
    reg.unregister_template("frag");
    let err = reg.render("page", &()).unwrap_err();
    assert!(
        matches!(err.reason(), RenderErrorReason::PartialNotFound(n) if n.as_str() == "frag"),
        "expected PartialNotFound for `frag`, got {err:?}"
    );
    assert!(
        err.to_string().contains("Partial not found frag"),
        "unexpected error text: {err}"
    );

    reg.register_partial("frag", "FRAG2").unwrap();
    assert_eq!(reg.render("page", &()).unwrap(), "FRAG2 HELPED");
}

#[cfg(feature = "dir_source")]
#[test]
fn dev_mode_unregister_directory_template_removes_only_target() {
    use handlebars::DirectorySourceOptions;

    let dir = tempdir().unwrap();
    let path_a = dir.path().join("a.hbs");
    let path_b = dir.path().join("b.hbs");
    write_file(&path_a, "A1");
    write_file(&path_b, "B1");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_templates_directory(dir.path(), DirectorySourceOptions::default())
        .unwrap();

    assert_eq!(reg.render("a", &()).unwrap(), "A1");
    assert_eq!(reg.render("b", &()).unwrap(), "B1");

    reg.unregister_template("a");
    assert_template_not_found(&reg.render("a", &()).unwrap_err(), "a");

    // the sibling template keeps working and still reloads from its file
    write_file(&path_b, "B2");
    assert_eq!(reg.render("b", &()).unwrap(), "B2");

    // the unregistered template is not resurrected by its old file
    write_file(&path_a, "A2-zombie");
    assert_template_not_found(&reg.render("a", &()).unwrap_err(), "a");

    // re-registering the same name from a string severs the directory source
    reg.register_template_string("a", "A3-string").unwrap();
    assert_eq!(reg.render("a", &()).unwrap(), "A3-string");
    write_file(&path_a, "A4-zombie");
    assert_eq!(reg.render("a", &()).unwrap(), "A3-string");
    assert_eq!(reg.render("b", &()).unwrap(), "B2");
}

#[test]
fn concurrent_render_reload_and_unregister() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("shared.hbs");
    write_file(&path, "old-header|old-body");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("shared", &path).unwrap();

    let reg = Arc::new(Mutex::new(reg));
    let barrier = Arc::new(Barrier::new(2));
    let stop = Arc::new(AtomicBool::new(false));

    let reader = {
        let reg = Arc::clone(&reg);
        let barrier = Arc::clone(&barrier);
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            let mut seen = Vec::new();
            barrier.wait();
            while !stop.load(Ordering::SeqCst) {
                // each render is a potential dev-mode reload from the source
                seen.push(reg.lock().unwrap().render("shared", &()));
                thread::yield_now();
            }
            seen
        })
    };

    barrier.wait();
    {
        let mut guard = reg.lock().unwrap();
        guard.unregister_template("shared");
        assert_template_not_found(&guard.render("shared", &()).unwrap_err(), "shared");
        guard
            .register_template_string("shared", "new-header|new-body")
            .unwrap();
        assert_eq!(guard.render("shared", &()).unwrap(), "new-header|new-body");
    }
    stop.store(true, Ordering::SeqCst);

    for result in reader.join().unwrap() {
        match result {
            Ok(output) => assert!(
                output == "old-header|old-body" || output == "new-header|new-body",
                "render observed a torn or unknown state: {output:?}"
            ),
            Err(err) => assert_template_not_found(&err, "shared"),
        }
    }

    // once the operation has completed, the old content never comes back,
    // even if the old source file is rewritten afterwards
    write_file(&path, "zombie-header|zombie-body");
    assert_eq!(
        reg.lock().unwrap().render("shared", &()).unwrap(),
        "new-header|new-body"
    );
}

#[test]
fn unregister_racing_source_file_rewrite() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("racy.hbs");
    write_file(&path, "before");

    let mut reg = Handlebars::new();
    reg.set_dev_mode(true);
    reg.register_template_file("racy", &path).unwrap();
    assert_eq!(reg.render("racy", &()).unwrap(), "before");

    let barrier = Arc::new(Barrier::new(2));
    let stop = Arc::new(AtomicBool::new(false));

    let writer = {
        let barrier = Arc::clone(&barrier);
        let stop = Arc::clone(&stop);
        let path = path.clone();
        thread::spawn(move || {
            barrier.wait();
            while !stop.load(Ordering::SeqCst) {
                write_file(&path, "rewritten");
                thread::yield_now();
            }
        })
    };

    // unregister on the other side of the barrier, while the source file
    // that used to feed dev-mode reloads is being rewritten
    barrier.wait();
    reg.unregister_template("racy");
    assert_template_not_found(&reg.render("racy", &()).unwrap_err(), "racy");
    stop.store(true, Ordering::SeqCst);
    writer.join().unwrap();

    // the rewrite storm is over; the unregistered template stays gone
    assert_template_not_found(&reg.render("racy", &()).unwrap_err(), "racy");
}
