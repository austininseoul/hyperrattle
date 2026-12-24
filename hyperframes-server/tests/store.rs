//! What [`ProjectStore`] guarantees about the file on disk.

use std::fs;
use std::path::PathBuf;

use hyperframes_server::{HfError, ProjectStore};
use rattlefx_engine::io_policy::IoPolicy;
use serde_json::json;

type Test = Result<(), Box<dyn std::error::Error>>;

struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("hf-store-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let project = Self(fs::canonicalize(dir)?);
        fs::write(project.file(), page("one"))?;
        Ok(project)
    }

    fn file(&self) -> PathBuf {
        self.0.join("index.html")
    }

    fn on_disk(&self) -> std::io::Result<String> {
        fs::read_to_string(self.file())
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn page(text: &str) -> String {
    format!(
        "<!doctype html><html><body><div id=\"root\" data-composition-id=\"main\" data-width=\"64\" data-height=\"64\" \
         data-duration=\"1\"><p id=\"t\" class=\"clip\" data-start=\"0\" data-duration=\"1\" data-track-index=\"0\">\
         {text}</p></div></body></html>"
    )
}

fn code<T>(result: Result<T, HfError>) -> Option<String> {
    result.err().map(|e| e.code)
}

#[test]
fn commands_cannot_replace_the_project_or_its_file() -> Test {
    let project = Project::new("guard")?;
    let mut policies = vec![IoPolicy::confined(&project.0, &project.0)?];
    policies.push(IoPolicy::unrestricted());
    for io in policies {
        let mut store = ProjectStore::open(&project.0, io)?;
        for id in ["app.openShowcase", "file.importAep", "file.new"] {
            assert_eq!(code(store.command(id, json!({ "kind": "title" }))).as_deref(), Some("command-refused"), "{id}");
        }
        for path in [project.file(), project.0.join("../").join(project.0.file_name().ok_or("name")?).join("index.html")] {
            let refused = store.command("file.saveAs", json!({ "path": path }));
            assert_eq!(code(refused).as_deref(), Some("output-is-project"), "{}", path.display());
        }
        assert_eq!(project.on_disk()?, page("one"));
        store.command("file.saveAs", json!({ "path": project.0.join("copy.ecproj") }))?;
        assert!(project.0.join("copy.ecproj").is_file());
    }
    Ok(())
}

#[test]
fn a_broken_file_can_be_replaced_but_not_patched_over() -> Test {
    let project = Project::new("broken")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::unrestricted())?;
    for next in ["one", "two"] {
        fs::write(project.file(), " ")?;
        assert!(store.undo().is_err());
        assert_eq!(project.on_disk()?, " ");
        store.set_html(page(next), "Set HTML")?;
        assert_eq!(project.on_disk()?, page(next));
    }
    fs::remove_file(project.file())?;
    store.set_html(page("two"), "Set HTML")?;
    assert_eq!(project.on_disk()?, page("two"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_write_respects_and_keeps_the_file_mode() -> Test {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new("mode")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::unrestricted())?;
    fs::set_permissions(project.file(), fs::Permissions::from_mode(0o444))?;
    assert_eq!(code(store.set_html(page("two"), "Set HTML")).as_deref(), Some("io-error"));
    assert_eq!((project.on_disk()?, store.html()), (page("one"), page("one").as_str()));
    fs::set_permissions(project.file(), fs::Permissions::from_mode(0o640))?;
    store.set_html(page("two"), "Set HTML")?;
    assert_eq!(fs::metadata(project.file())?.permissions().mode() & 0o777, 0o640);
    Ok(())
}

#[test]
fn an_unreadable_file_is_kept_as_a_backup() -> Test {
    let project = Project::new("backup")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::confined(&project.0, &project.0)?)?;
    let bad: [(&[u8], &str); 3] = [(b"KEEP \xff", "two"), (b"KEEP \xfe", "two"), (b" ", "three")];
    for (n, (bytes, next)) in bad.into_iter().enumerate() {
        fs::write(project.file(), bytes)?;
        let revision = store.revision();
        assert!(store.set_html(" ".to_string(), "Set HTML").is_err());
        let change = store.set_html(page(next), "Set HTML")?;
        let backup = project.0.join(format!("index.html.backup-{}", n + 1));
        assert!(change.changed && change.html_changed && change.revision > revision, "{change:?}");
        assert!(change.warnings.iter().any(|w| w.contains(&backup.display().to_string())), "{change:?}");
        assert_eq!((fs::read(backup)?.as_slice(), project.on_disk()?), (bytes, page(next)));
    }
    assert_eq!(fs::read_dir(&project.0)?.count(), 4);

    fs::remove_file(project.file())?;
    assert_eq!(store.set_html(page("four"), "Set HTML")?.warnings, Vec::<String>::new());
    // What cannot be read cannot be backed up, so it must stay.
    fs::remove_file(project.file())?;
    fs::create_dir(project.file())?;
    assert_eq!(code(store.set_html(page("five"), "Set HTML")).as_deref(), Some("backup-failed"));
    assert!(project.file().is_dir());
    Ok(())
}

#[test]
fn the_composition_of_the_html_stays_active() -> Test {
    let project = Project::new("comp")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::unrestricted())?;
    let active = store.project().active_comp_id;
    let (_, change) = store.command("comp.new", json!({ "name": "Z" }))?;
    assert!(change.warnings.iter().any(|w| w.contains("not saved")), "{change:?}");
    assert_eq!((store.project().active_comp_id, project.on_disk()?), (active, page("one")));

    let (_, change) = store.command("comp.setActive", json!({ "comp": "Z" }))?;
    assert!(!change.changed && change.warnings.len() == 1, "{change:?}");
    assert_eq!(store.project().active_comp_id, active);

    let before = store.project().clone();
    let refused = store.command("comp.delete", json!({ "comp": active }));
    assert_eq!(code(refused).as_deref(), Some("command-refused"));
    assert!(*store.project() == before && project.on_disk()? == page("one"));
    Ok(())
}

#[test]
fn saving_a_copy_is_no_edit() -> Test {
    let project = Project::new("copy")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::unrestricted())?;
    for id in ["file.saveAs", "file.save"] {
        let (_, change) = store.command(id, json!({ "path": project.0.join("copy.ecproj") }))?;
        assert!(!change.changed && change.warnings.is_empty(), "{id}: {change:?}");
    }
    assert_eq!((store.undo_label(), store.revision()), (None, 1));
    Ok(())
}

#[test]
fn a_partly_saved_change_warns() -> Test {
    let project = Project::new("partly")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::unrestricted())?;
    let (added, change) = store.with_session("batch", |s| {
        s.dispatch("layer.newSolid", json!({ "name": "S" }))?;
        s.dispatch("layer.setLabel", json!({ "layer": "S", "label": 7 }))
    })?;
    added?;
    // The label is not part of the HTML format, so a real bridge captures the layer at most.
    assert!(change.changed && change.warnings.iter().any(|w| w.contains("not saved")), "{change:?}");
    Ok(())
}

#[test]
fn a_denied_path_in_a_command_has_its_own_code() -> Test {
    let project = Project::new("denied")?;
    let mut store = ProjectStore::open(&project.0, IoPolicy::confined(&project.0, &project.0)?)?;
    let denied = store.command("file.exportLottie", json!({ "path": "../../outside/q.json" }));
    assert_eq!(code(denied).as_deref(), Some("access-denied"));
    Ok(())
}
