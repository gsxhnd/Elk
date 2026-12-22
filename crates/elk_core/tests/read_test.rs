//! Snapshot / status / diff assertions over generated fixture repositories
//! (docs/plan/02 "测试策略" and docs/plan/03 "边界场景清单").

mod common;

use std::path::PathBuf;
use std::time::SystemTime;

use common::{Fixture, clean_repo};
use elk_core::model::{ChangeKind, HeadState, RepoState};
use elk_core::read::{self, DiffSide};

#[test]
fn unborn_branch_snapshot() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("empty");
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.head, HeadState::Unborn);
    assert_eq!(snapshot.state, RepoState::Clean);
    assert_eq!(snapshot.last_commit, None);
    assert_eq!(snapshot.ahead, None);
    assert_eq!(snapshot.behind, None);
    assert!(!snapshot.flags.bare);

    fixture.write(&repo, "notes.txt", "x\n");
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.counts.untracked, 1);
    assert_eq!(snapshot.counts.total(), 1);
}

#[test]
fn clean_repo_snapshot() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "clean");
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(
        snapshot.head,
        HeadState::Branch {
            name: "main".to_string(),
            upstream: None
        }
    );
    assert_eq!(snapshot.counts.total(), 0);
    let commit = snapshot.last_commit.unwrap();
    assert_eq!(commit.summary, "add main");
    assert_eq!(commit.author, "Elk Test");
    assert!(commit.time <= SystemTime::now());
    assert_eq!(snapshot.remotes, Vec::<String>::new());
    assert_eq!(snapshot.worktrees, 1);
}

#[test]
fn staged_unstaged_untracked_counts() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "mixed");
    // staged: modify + add
    fixture.write(&repo, "README.md", "changed\n");
    fixture.write(&repo, "new.rs", "fn x() {}\n");
    fixture.git_in(&repo, &["add", "README.md", "new.rs"]);
    // unstaged: modify tracked file
    fixture.write(&repo, "src/main.rs", "fn main() { /* dirty */ }\n");
    // untracked
    fixture.write(&repo, "notes.txt", "scratch\n");

    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.counts.staged, 2);
    assert_eq!(snapshot.counts.unstaged, 1);
    assert_eq!(snapshot.counts.untracked, 1);
    assert_eq!(snapshot.counts.conflicted, 0);

    let status = read::full_status(&repo).unwrap();
    let staged: Vec<String> = status
        .staged
        .iter()
        .map(|f| f.path.to_string_lossy().to_string())
        .collect();
    assert_eq!(staged, vec!["README.md", "new.rs"]);
    assert_eq!(status.unstaged.len(), 1);
    assert_eq!(status.untracked.len(), 1);
    assert_eq!(status.untracked[0].status, ChangeKind::Untracked);
    assert!(status.conflicted.is_empty());
}

#[test]
fn detached_head_snapshot() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "detached");
    let oid = fixture
        .git_in(&repo, &["rev-parse", "HEAD~1"])
        .trim()
        .to_string();
    fixture.git_in(&repo, &["checkout", "-q", "--detach", "HEAD~1"]);
    let snapshot = read::light_snapshot(&repo).unwrap();
    match &snapshot.head {
        HeadState::Detached(head_oid) => {
            assert!(oid.starts_with(head_oid) || head_oid.starts_with(&oid[..7]));
        }
        other => panic!("expected detached head, got {other:?}"),
    }
}

#[test]
fn ahead_behind_upstream() {
    let fixture = Fixture::new();
    let remote = fixture.init_remote("remote.git");
    let origin = clean_repo(&fixture, "origin");
    fixture.git_in(
        &origin,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    fixture.git_in(&origin, &["push", "-q", "-u", "origin", "main"]);

    // Clone: in sync.
    let clone = fixture.path("clone");
    fixture.git_in(
        fixture.root(),
        &[
            "clone",
            "-q",
            remote.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    fixture.git_in(&clone, &["config", "user.name", "Elk Test"]);
    fixture.git_in(&clone, &["config", "user.email", "elk@test.local"]);
    let snapshot = read::light_snapshot(&clone).unwrap();
    assert_eq!(snapshot.ahead, Some(0));
    assert_eq!(snapshot.behind, Some(0));
    assert_eq!(
        snapshot.head,
        HeadState::Branch {
            name: "main".to_string(),
            upstream: Some("origin/main".to_string())
        }
    );
    assert_eq!(snapshot.remotes, vec!["origin".to_string()]);

    // Local commit -> ahead 1.
    fixture.write(&clone, "local.txt", "l\n");
    fixture.commit(&clone, "local work");
    let snapshot = read::light_snapshot(&clone).unwrap();
    assert_eq!(snapshot.ahead, Some(1));
    assert_eq!(snapshot.behind, Some(0));

    // Remote advances + fetch -> ahead 1, behind 1.
    fixture.write(&origin, "remote.txt", "r\n");
    fixture.commit(&origin, "remote work");
    fixture.git_in(&origin, &["push", "-q", "origin", "main"]);
    fixture.git_in(&clone, &["fetch", "-q", "origin"]);
    let snapshot = read::light_snapshot(&clone).unwrap();
    assert_eq!(snapshot.ahead, Some(1));
    assert_eq!(snapshot.behind, Some(1));
    assert!(
        snapshot.last_fetched.is_some(),
        "FETCH_HEAD mtime should be recorded"
    );
}

#[test]
fn merge_conflict_state() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "merge");
    fixture.write(&repo, "file.txt", "base\n");
    fixture.commit(&repo, "base");
    fixture.git_in(&repo, &["checkout", "-q", "-b", "feature"]);
    fixture.write(&repo, "file.txt", "feature\n");
    fixture.commit(&repo, "feature change");
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    fixture.write(&repo, "file.txt", "main\n");
    fixture.commit(&repo, "main change");
    let (ok, _) = fixture.git_in_allow_fail(&repo, &["merge", "feature"]);
    assert!(!ok, "merge should conflict");

    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.state, RepoState::Merge);
    assert_eq!(snapshot.counts.conflicted, 1);

    let status = read::full_status(&repo).unwrap();
    assert_eq!(
        status.conflicted,
        vec![PathBuf::from("file.txt")],
        "conflicted file listed"
    );
}

#[test]
fn rebase_in_progress_state() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "rebase");
    fixture.write(&repo, "file.txt", "base\n");
    fixture.commit(&repo, "base");
    fixture.git_in(&repo, &["checkout", "-q", "-b", "feature"]);
    fixture.write(&repo, "file.txt", "feature\n");
    fixture.commit(&repo, "feature change");
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    fixture.write(&repo, "file.txt", "main\n");
    fixture.commit(&repo, "main change");
    fixture.git_in(&repo, &["checkout", "-q", "feature"]);
    let (ok, _) = fixture.git_in_allow_fail(&repo, &["rebase", "main"]);
    assert!(!ok, "rebase should conflict");

    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.state, RepoState::Rebase);
    assert_eq!(snapshot.counts.conflicted, 1);
    assert_eq!(snapshot.state.marker(), Some("REBASE"));
}

#[test]
fn linked_worktree_count_and_flags() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "main");
    fixture.git_in(
        &repo,
        &["worktree", "add", "-q", "-b", "feature", "../feat"],
    );
    let snapshot = read::light_snapshot(&repo).unwrap();
    assert_eq!(snapshot.worktrees, 2);
    assert!(!snapshot.flags.linked_worktree);

    let linked = read::light_snapshot(&fixture.path("feat")).unwrap();
    assert!(linked.flags.linked_worktree);
    assert_eq!(linked.worktrees, 2);
}

#[test]
fn bare_repo_flags() {
    let fixture = Fixture::new();
    let remote = fixture.init_remote("remote.git");
    let snapshot = read::light_snapshot(&remote).unwrap();
    assert!(snapshot.flags.bare);
}

#[test]
fn rename_detection_in_full_status() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "rename");
    fixture.git_in(&repo, &["mv", "src/main.rs", "src/lib.rs"]);
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.staged.len(), 1);
    let change = &status.staged[0];
    assert_eq!(change.path, PathBuf::from("src/lib.rs"));
    assert_eq!(change.old_path, Some(PathBuf::from("src/main.rs")));
    assert_eq!(change.status, ChangeKind::Renamed);
}

#[test]
fn diff_generation() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "diff");
    fixture.write(&repo, "src/main.rs", "fn main() {\n    new();\n}\n");
    fixture.write(&repo, "staged.txt", "staged\n");
    fixture.git_in(&repo, &["add", "staged.txt"]);
    fixture.write(&repo, "untracked.txt", "line one\nline two\n");

    let unstaged = read::diff_file(
        &repo,
        std::path::Path::new("src/main.rs"),
        DiffSide::Unstaged,
    )
    .unwrap();
    assert!(unstaged.text.contains("-fn main() {}"));
    assert!(unstaged.text.contains("+fn main() {"));
    assert!(unstaged.additions >= 1);
    assert!(unstaged.deletions >= 1);
    assert!(!unstaged.binary);

    let staged =
        read::diff_file(&repo, std::path::Path::new("staged.txt"), DiffSide::Staged).unwrap();
    assert!(staged.text.contains("+staged"));
    assert!(staged.additions == 1);

    let untracked = read::diff_file(
        &repo,
        std::path::Path::new("untracked.txt"),
        DiffSide::Untracked,
    )
    .unwrap();
    assert!(untracked.text.contains("new file mode"));
    assert!(untracked.text.contains("+line one"));
    assert_eq!(untracked.additions, 2);
    assert_eq!(untracked.deletions, 0);
}

#[test]
fn binary_file_marked() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "binary");
    std::fs::write(repo.join("blob.bin"), [0u8, 1, 2, 3, 0, 5]).unwrap();
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.untracked.len(), 1);
    assert!(status.untracked[0].binary);
    let diff =
        read::diff_file(&repo, std::path::Path::new("blob.bin"), DiffSide::Untracked).unwrap();
    assert!(diff.binary);
}

#[test]
fn missing_path_error() {
    let err = read::light_snapshot(std::path::Path::new("/no/such/repo")).unwrap_err();
    assert!(matches!(
        err,
        elk_core::error::RepoError::MissingPath { .. }
    ));
}

#[test]
fn non_ascii_and_spaced_paths() {
    let fixture = Fixture::new();
    let repo = clean_repo(&fixture, "spaced repo");
    fixture.write(&repo, "目录 with space/文件.txt", "内容\n");
    let status = read::full_status(&repo).unwrap();
    assert_eq!(status.untracked.len(), 1);
    assert_eq!(
        status.untracked[0].path,
        PathBuf::from("目录 with space/文件.txt")
    );
}

#[test]
fn commit_file_stats_and_branches_containing() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo("repo");
    fixture.write(&repo, "src/main.rs", "fn main() {}\n");
    fixture.write(&repo, "docs/readme.md", "hello\n");
    fixture.git_in(&repo, &["add", "."]);
    fixture.git_in(&repo, &["commit", "-q", "-m", "first"]);
    fixture.write(&repo, "src/main.rs", "fn main() {\n    run();\n}\n");
    std::fs::remove_file(repo.join("docs/readme.md")).unwrap();
    fixture.git_in(&repo, &["add", "-A"]);
    fixture.git_in(&repo, &["commit", "-q", "-m", "second"]);
    let oid = fixture
        .git_in(&repo, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let first = fixture
        .git_in(&repo, &["rev-parse", "HEAD~1"])
        .trim()
        .to_owned();

    // Per-file statistics of the second commit.
    let stats = read::commit_file_stats(&repo, &oid).unwrap();
    let by_name: Vec<(String, usize, usize)> = stats
        .iter()
        .map(|(path, a, d)| (path.to_string_lossy().into_owned(), *a, *d))
        .collect();
    let main = by_name
        .iter()
        .find(|(name, _, _)| name == "src/main.rs")
        .unwrap();
    assert!(main.1 >= 1 && main.2 == 1, "{by_name:?}");
    let docs = by_name
        .iter()
        .find(|(name, _, _)| name == "docs/readme.md")
        .unwrap();
    assert_eq!((docs.1, docs.2), (0, 1), "{by_name:?}");

    // Both commits are on main; a side branch also contains the first commit.
    fixture.git_in(&repo, &["checkout", "-q", "-b", "side", &first]);
    fixture.git_in(&repo, &["checkout", "-q", "main"]);
    let containing = read::branches_containing(&repo, &first).unwrap();
    assert_eq!(containing, ["main", "side"]);
    let containing = read::branches_containing(&repo, &oid).unwrap();
    assert_eq!(containing, ["main"]);
}
