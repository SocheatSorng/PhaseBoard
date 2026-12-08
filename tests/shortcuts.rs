//! Phase 4 keyboard shortcuts: the markup they rely on and the script's rules. (The keys
//! themselves are checked in a browser on the UI harness.)

mod common;

use common::get;

#[tokio::test]
async fn every_page_has_the_shortcut_list_and_a_hidden_button() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    for path in [
        "/",
        "/p/PLUG",
        "/t/PLUG-1",
        "/search?q=x",
        "/p/PLUG/activity",
    ] {
        let b = get(&router, path).await.body;
        assert!(b.contains("<dialog id=\"shortcuts\""), "{path}");
        // Without JavaScript the button would do nothing, so it starts hidden.
        assert!(
            b.contains("id=\"shortcuts-button\" hidden"),
            "{path}: button not hidden"
        );
        assert!(b.contains("id=\"site-q\""), "{path}: no search box for /");
    }
}

#[tokio::test]
async fn shortcut_targets_are_visible_links() {
    let (_dir, repo, router) = common::app().await;
    common::seed(&repo).await;
    let board = get(&router, "/p/PLUG").await.body;
    assert!(board.contains("href=\"/p/PLUG/new\" data-shortcut=\"n\""));
    let task = get(&router, "/t/PLUG-1").await.body;
    assert!(task.contains("href=\"/t/PLUG-1/edit\" data-shortcut=\"e\""));
    // An archived project has no New task, so "n" has nothing to follow.
    let old = get(&router, "/p/OLD").await.body;
    assert!(!old.contains("data-shortcut=\"n\""));
}

#[tokio::test]
async fn the_script_ignores_typing_and_modifiers_and_adds_no_markup() {
    let (_dir, _repo, router) = common::app().await;
    let js = get(&router, "/static/app.js").await.body;
    assert!(js.contains("input, textarea, select, [contenteditable]"));
    assert!(js.contains("e.ctrlKey || e.altKey || e.metaKey"));
    assert_eq!(js.matches("innerHTML").count(), 1, "only the board swap");
    for bad in ["outerHTML", "insertAdjacentHTML", "document.write", "eval("] {
        assert!(!js.contains(bad), "app.js uses {bad}");
    }
}
