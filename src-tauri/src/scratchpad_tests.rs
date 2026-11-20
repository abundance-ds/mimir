use super::*;
use tempfile::tempdir;

#[test]
fn projects_have_independent_plain_files_and_histories() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    let mut first = Notebook::open(a.path(), true).unwrap();
    let mut second = Notebook::open(b.path(), true).unwrap();
    first.save("A draft", "").unwrap();
    second.save("B draft", "").unwrap();
    fs::write(&first.path, "A agent edit").unwrap();
    assert!(first.refresh().unwrap());
    assert!(!second.refresh().unwrap());
    assert_eq!(second.snapshot().content, "B draft");
    assert_eq!(
        first
            .history
            .iter()
            .map(|s| s.content.as_str())
            .collect::<Vec<_>>(),
        ["", "A draft", "A agent edit"]
    );
    assert_eq!(fs::read_to_string(&first.path).unwrap(), "A agent edit");
    assert!(!fs::symlink_metadata(&first.path)
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!a.path().join("scratchpad.md").exists());
    assert!(first.save("Human text", "A draft").is_err());
    first.save("Human text", "A agent edit").unwrap();
    let restored = Notebook::open(a.path(), false).unwrap();
    assert_eq!(restored.snapshot().content, "Human text");
    assert!(restored.history.iter().any(|s| s.content == "A agent edit"));
}

#[test]
fn history_is_bounded_and_a_missing_file_is_not_clear() {
    let root = tempdir().unwrap();
    let mut book = Notebook::open(root.path(), true).unwrap();
    for n in 0..105 {
        book.save(&n.to_string(), &book.content.clone()).unwrap();
    }
    assert_eq!(book.history.len(), 100);
    assert_eq!(book.history[0].content, "5");
    assert!(book
        .history
        .windows(2)
        .all(|pair| pair[0].time < pair[1].time));
    fs::remove_file(&book.path).unwrap();
    assert!(!book.refresh().unwrap());
    assert_eq!(book.content, "104");
    assert!(book.save("", "104").is_err());
    assert!(Notebook::open(root.path(), true).is_err());
    assert!(!book.path.exists());
}

#[test]
fn captures_offline_text_and_preserves_corrupt_history() {
    let root = tempdir().unwrap();
    let mut book = Notebook::open(root.path(), true).unwrap();
    book.save("Before closing", "").unwrap();
    fs::write(&book.path, "After closing").unwrap();
    let book = Notebook::open(root.path(), false).unwrap();
    assert_eq!(book.content, "After closing");
    fs::write(&book.journal, "{broken").unwrap();
    let book = Notebook::open(root.path(), false).unwrap();
    assert_eq!(book.content, "After closing");
    assert_eq!(book.history.len(), 1);
    assert!(fs::read_dir(book.journal.parent().unwrap())
        .unwrap()
        .flatten()
        .any(|entry| {
            entry.path() != book.journal
                && fs::read_to_string(entry.path()).ok().as_deref() == Some("{broken")
        }));
}

#[test]
fn failed_writes_keep_the_saved_baseline_and_recovery_text() {
    let root = tempdir().unwrap();
    let mut book = Notebook::open(root.path(), true).unwrap();
    book.save("Saved", "").unwrap();
    let journal = book.journal.clone();
    book.journal = root.path().join("blocked");
    fs::create_dir(&book.journal).unwrap();
    assert!(book.save("Unsaved", "Saved").is_err());
    assert_eq!(book.content, "Saved");
    book.journal = journal;
    let mut permissions = fs::metadata(&book.path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&book.path, permissions).unwrap();
    assert!(book.save("Recover me", "Saved").is_err());
    assert_eq!(book.snapshot().content, "Saved");
    assert!(book.history.iter().any(|s| s.content == "Recover me"));
    assert_eq!(fs::read_to_string(&book.path).unwrap(), "Saved");
}

#[test]
fn tracked_files_are_not_adopted_or_untracked() {
    let root = tempdir().unwrap();
    git(root.path(), &["init"]).unwrap();
    fs::create_dir(root.path().join(".mimir")).unwrap();
    fs::write(path_at(root.path()), "Tracked text").unwrap();
    git(root.path(), &["add", ".mimir/scratchpad.md"]).unwrap();
    assert!(Notebook::open(root.path(), true)
        .err()
        .unwrap()
        .contains("tracked"));
    assert_eq!(
        fs::read_to_string(path_at(root.path())).unwrap(),
        "Tracked text"
    );
    assert!(!root.path().join(".mimir/scratchpad-history.json").exists());
}

#[test]
#[cfg(unix)]
fn links_and_unrelated_root_documents_are_not_changed() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    fs::create_dir(a.path().join(".mimir")).unwrap();
    fs::write(b.path().join("note.md"), "Keep").unwrap();
    std::os::unix::fs::symlink(b.path().join("note.md"), path_at(a.path())).unwrap();
    assert!(Notebook::open(a.path(), true).is_err());
    fs::remove_file(path_at(a.path())).unwrap();
    fs::write(a.path().join("scratchpad.md"), "Ordinary project document").unwrap();
    Notebook::open(a.path(), true).unwrap();
    assert_eq!(
        fs::read_to_string(a.path().join("scratchpad.md")).unwrap(),
        "Ordinary project document"
    );
    assert!(resolve(&a.path().join("scratchpad.md")).unwrap().is_none());
    assert!(resolve(&path_at(a.path())).unwrap().is_some());
}

#[test]
fn ignore_rules_are_local_idempotent_and_keep_history_out_of_completion() {
    let root = tempdir().unwrap();
    git(root.path(), &["init"]).unwrap();
    fs::write(root.path().join(".ignore"), "build/\n").unwrap();
    let book = Notebook::open(root.path(), true).unwrap();
    let rules = fs::read(root.path().join(".ignore")).unwrap();
    prepare_ignore_rules(&book.workspace).unwrap();
    assert_eq!(rules, fs::read(root.path().join(".ignore")).unwrap());
    assert!(git(root.path(), &["check-ignore", ".mimir/scratchpad.md"]).is_some());
    assert!(git(
        root.path(),
        &["check-ignore", ".mimir/scratchpad-history.json"]
    )
    .is_some());
    assert!(!root.path().join(".gitignore").exists());
    let output = std::process::Command::new("rg")
        .args(["--files", "--hidden"])
        .current_dir(root.path())
        .output()
        .unwrap();
    let files = String::from_utf8_lossy(&output.stdout);
    assert!(files.lines().any(|line| line == ".mimir/scratchpad.md"));
    assert!(!files
        .lines()
        .any(|line| line == ".mimir/scratchpad-history.json"));
}

#[test]
fn nested_project_names_are_literal_in_git_exclusions() {
    let repo = tempdir().unwrap();
    git(repo.path(), &["init"]).unwrap();
    let project = repo.path().join("project [draft]");
    fs::create_dir(&project).unwrap();
    Notebook::open(&project, true).unwrap();
    assert!(git(&project, &["check-ignore", ".mimir/scratchpad.md"]).is_some());
    assert!(git(
        &project,
        &[
            "check-ignore",
            ".mimir/.scratchpad-history.json.1.2.3.4.tmp"
        ]
    )
    .is_some());
}

#[test]
fn worktrees_keep_separate_documents_even_with_the_same_workspace_descriptor() {
    let repo = tempdir().unwrap();
    git(repo.path(), &["init"]).unwrap();
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ],
    )
    .unwrap();
    let linked = repo.path().join("linked");
    git(
        repo.path(),
        &[
            "worktree",
            "add",
            "-b",
            "scratchpad-test",
            linked.to_str().unwrap(),
        ],
    )
    .unwrap();
    let mut a = Notebook::open(repo.path(), true).unwrap();
    let mut b = Notebook::open(&linked, true).unwrap();
    for root in [repo.path(), linked.as_path()] {
        fs::write(root.join(".mimir/workspace.toml"), "id = 'same-id'\n").unwrap();
    }
    a.save("Main checkout", "").unwrap();
    b.save("Worktree", "").unwrap();
    assert_ne!(a.path, b.path);
    assert_eq!(
        Notebook::open(repo.path(), false).unwrap().content,
        "Main checkout"
    );
    assert_eq!(Notebook::open(&linked, false).unwrap().content, "Worktree");
    assert!(git(&linked, &["check-ignore", ".mimir/scratchpad.md"]).is_some());
    assert!(git(&linked, &["check-ignore", ".mimir/workspace.toml"]).is_none());
}

#[test]
#[cfg(unix)]
fn a_symlinked_project_folder_resolves_once_but_a_shared_mimir_directory_is_refused() {
    let root = tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&project, &alias).unwrap();
    let book = Notebook::open(&alias, true).unwrap();
    assert_eq!(resolve(&path_at(&alias)).unwrap().unwrap(), book.path);
    let other = root.path().join("other");
    fs::create_dir(&other).unwrap();
    std::os::unix::fs::symlink(project.join(".mimir"), other.join(".mimir")).unwrap();
    assert!(Notebook::open(&other, true).is_err());
}
