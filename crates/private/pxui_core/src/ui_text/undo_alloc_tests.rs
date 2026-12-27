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
