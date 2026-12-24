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
