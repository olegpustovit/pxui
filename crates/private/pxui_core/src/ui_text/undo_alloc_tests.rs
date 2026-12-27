use super::*;
use mem_sys as _;

fn editor() -> Ui {
    Ui::create(input::Platform::Apple, None, pxui_text::Text::new(&[pxui_text::PRAGMASEVKA]))
}

#[test]
fn external_prefix_preserves_undo_without_cloning_the_history() {
    let mut ui = editor();
    let mut edit = ui.load_text_edit(1, "base ");
    ui.edit_replacement(&mut edit, 5, 5, "one", Some(EditRun::Insert));
    ui.save_text_edit(&edit);
    mem_sys::local_reset();
    let mut edit = ui.load_text_edit_into(1, "!base one", edit.text);
    let allocations = mem_sys::local_alloc_count();
    assert!(ui.undo_text(&mut edit, false));
    assert_eq!(edit.text, "!base ");
    assert_eq!(allocations, 0);
}

#[test]
fn typed_replacements_and_the_saved_value_keep_warm_storage() {
    let mut ui = editor();
    let mut edit = ui.load_text_edit(1, "12345678");
    ui.edit_replacement(&mut edit, 0, 1, "a", Some(EditRun::Insert));
    ui.edit_group = None;
    ui.save_text_edit(&edit);
    mem_sys::local_reset();
    ui.edit_replacement(&mut edit, 0, 1, "é", Some(EditRun::Insert));
    ui.save_text_edit(&edit);
    let allocations = mem_sys::local_alloc_count();
    assert_eq!(ui.edit_value, "é2345678");
    assert!(ui.undo_text(&mut edit, false));
    assert_eq!(edit.text, "a2345678");
    assert_eq!(allocations, 0);
}

#[test]
fn reopening_a_query_can_restore_both_timelines_without_allocating() {
    let mut ui = editor();
    let mut edit = ui.load_text_edit(1, "");
    ui.edit_replacement(&mut edit, 0, 0, "old", Some(EditRun::Insert));
    ui.save_text_edit(&edit);
    let mut edit = ui.load_text_edit_into(1, "", edit.text);
    ui.edit_replacement(&mut edit, 0, 0, "new", Some(EditRun::Insert));
    ui.save_text_edit(&edit);
    mem_sys::local_reset();
    let edit = ui.load_text_edit_into(1, "old", edit.text);
    let mut edit = ui.load_text_edit_into(1, "new", edit.text);
    let allocations = mem_sys::local_alloc_count();
    assert!(ui.undo_text(&mut edit, false));
    assert_eq!(edit.text, "");
    assert_eq!(allocations, 0);
}

#[test]
fn a_repeated_query_reset_reuses_the_text_and_undo_buffers() {
    let mut ui = editor();
    let mut buffer = String::new();
    for round in 0..6 {
        mem_sys::local_reset();
        let mut edit = ui.load_text_edit_into(1, "", buffer);
        let open = mem_sys::local_alloc_count();
        mem_sys::local_reset();
        ui.edit_replacement(&mut edit, 0, 0, "Track", Some(EditRun::Insert));
        ui.save_text_edit(&edit);
        let typing = mem_sys::local_alloc_count();
        if round >= 2 {
            assert_eq!((open, typing), (0, 0));
            assert_eq!(ui.edit_shelf.len(), round.min(4));
        }
        buffer = edit.text;
    }
}

#[test]
fn reused_timeline_restores_the_latest_selection_and_never_shelves_secrets() {
    let mut ui = editor();
    let mut edit = ui.load_text_edit(1, "");
    ui.edit_replacement(&mut edit, 0, 0, "Track", None);
    ui.edit_replacement(&mut edit, 5, 5, "!", None);
    assert!(ui.undo_text(&mut edit, false));
    ui.save_text_edit(&edit);

    let mut edit = ui.load_text_edit_into(1, "", edit.text);
    ui.edit_replacement(&mut edit, 0, 0, "Tr", None);
    ui.edit_replacement(&mut edit, 2, 2, "ack", None);
    (edit.caret, edit.anchor) = (4, 1);
    ui.save_text_edit(&edit);
    let edit = ui.load_text_edit_into(1, "", edit.text);
    assert_eq!((edit.caret, edit.anchor), (0, 0));
    assert!(ui.edit_undo.is_empty() && ui.edit_redo.is_empty());
    assert!(ui.edit_pending.is_none());

    let mut edit = ui.load_text_edit_into(1, "Track", edit.text);
    assert_eq!((edit.caret, edit.anchor), (4, 1));
    assert!(ui.undo_text(&mut edit, false));
    assert_eq!(edit.text, "Tr");
    assert!(ui.undo_text(&mut edit, true));
    assert_eq!(edit.text, "Track");
    assert!(!ui.undo_text(&mut edit, true));
    ui.save_text_edit(&edit);

    ui.focus_box(&UiBox { box_key: 1, ..UiBox::default() });
    ui.restore_composition("marked text".into());
    let secret = ui.load_secure_edit(1, "sample password", edit.text);
    assert!(ui.composition().is_empty());
    assert_eq!((secret.caret, secret.anchor), (15, 15));
    ui.save_text_edit(&secret);
    assert!(ui.edit_value.is_empty() && ui.edit_shelf.is_empty());
    assert!(ui.edit_shelf_spares.iter().all(|slot| slot.value.is_empty()));
    let mut edit = ui.load_text_edit_into(1, "", secret.text);
    assert!(edit.text.is_empty());
    assert_eq!((edit.caret, edit.anchor), (0, 0));
    assert!(!ui.undo_text(&mut edit, false) && !ui.undo_text(&mut edit, true));
}

#[test]
fn matching_queries_keep_each_timeline_until_it_is_restored() {
    let mut ui = editor();
    let mut edit = ui.load_text_edit(1, "");
    ui.edit_replacement(&mut edit, 0, 0, "Track", None);
    ui.edit_replacement(&mut edit, 5, 5, "!", None);
    assert!(ui.undo_text(&mut edit, false));
    ui.save_text_edit(&edit);

    let mut edit = ui.load_text_edit_into(1, "", edit.text);
    ui.edit_replacement(&mut edit, 0, 0, "Track", None);
    ui.save_text_edit(&edit);
    let edit = ui.load_text_edit_into(1, "", edit.text);
    let mut edit = ui.load_text_edit_into(1, "Track", edit.text);
    assert!(!ui.undo_text(&mut edit, true));
    ui.edit_replacement(&mut edit, 5, 5, "?", None);
    ui.save_text_edit(&edit);

    let mut edit = ui.load_text_edit_into(1, "Track", edit.text);
    assert!(ui.undo_text(&mut edit, true));
    assert_eq!(edit.text, "Track!");
}
