mod common;

use std::collections::BTreeMap;

use bridge_core::mnemo::{Block, BlockType, Folder, Note, Payload, Span};
use bridge_core::notion::{push_package, PushOptions, PushResult};
use bridge_core::package::write_package;
use bridge_core::{Error, Progress};
use common::*;
use serde_json::{json, Value};

fn table(rows: usize) -> Block {
    let row = |i: usize| {
        let cell = blk(BlockType::TableCell).spans(vec![Span::plain(i.to_string())]).payload(Payload::cell());
        blk(BlockType::TableRow).children(vec![cell])
    };
    blk(BlockType::Table)
        .payload(Payload::table(vec![false; rows], vec![false]))
        .children((0..rows).map(row).collect())
}

fn split(left: Vec<Block>, right: Vec<Block>) -> Block {
    let group = |blocks| blk(BlockType::ColumnGroup).children(blocks);
    blk(BlockType::TwoColumn)
        .payload(Payload::TwoColumn { split_ratio: 0.5 })
        .children(vec![group(left), group(right)])
}

fn page_ref(id: &str) -> Block {
    blk(BlockType::Page).payload(Payload::Page { reference_note_id: id.to_owned() })
}

fn parent_and_child(blocks: Vec<Block>) -> [Note; 2] {
    let mut child = note("n2", "Child", vec![text_block("inner")]);
    child.parent_note_id = Some("n1".to_owned());
    [note("n1", "Parent", blocks), child]
}

fn folder(id: &str, name: &str, parent: Option<&str>, order: usize) -> Folder {
    Folder { id: id.into(), name: name.into(), parent_id: parent.map(str::to_owned), order }
}

#[test]
fn a_page_is_created_with_its_title_and_icon() {
    let fake = FakeNotion::default();
    let mut only = note("n1", "Note", vec![text_block("hello")]);
    only.emoji = Some("⚛️".into());
    let result = push_all(&fake, &[only], &[], &BTreeMap::new());
    let state = fake.state();
    assert_eq!(state.titles(), ["Note"]);
    assert_eq!(state.created()[0]["icon"]["emoji"], "⚛️");
    assert_eq!((result.pages, result.blocks), (1, 1));
}

#[test]
fn blocks_are_appended_one_hundred_at_a_time() {
    let (fake, result) = push_blocks((0..250).map(|i| text_block(&format!("p{i}"))).collect());
    let sizes: Vec<usize> = fake.state().appends().iter().map(|(_, c)| c.len()).collect();
    assert_eq!(sizes, [100, 100, 50]);
    assert_eq!(result.blocks, 250);
}

#[test]
fn nested_children_are_appended_to_the_created_parent() {
    let inner = blk(BlockType::BulletList).spans(vec![Span::plain("inner")]);
    let outer = blk(BlockType::BulletList).spans(vec![Span::plain("outer")]).children(vec![inner]);
    let (fake, _) = push_blocks(vec![outer]);
    let state = fake.state();
    assert_eq!(state.appends().len(), 2);
    assert!(state.appends()[1].0.starts_with("block"));
}

#[test]
fn heading_children_follow_the_heading() {
    let heading = blk(BlockType::Heading1).spans(vec![Span::plain("H")]).children(vec![text_block("under")]);
    let (fake, _) = push_blocks(vec![heading]);
    let state = fake.state();
    let kinds: Vec<&Value> = state.appends()[0].1.iter().map(|b| &b["type"]).collect();
    assert_eq!(kinds, ["heading_1", "paragraph"]);
}

#[test]
fn an_image_is_uploaded_and_attached() {
    let path = format!("{}.png", "a".repeat(32));
    let payload = Payload::Image { path: path.clone(), alt: "cap".into(), width: 0, align: "left" };
    let image = blk(BlockType::Image).spans(vec![Span::plain("cap")]).payload(payload);
    let fake = FakeNotion::default();
    let assets = BTreeMap::from([(path.clone(), PNG.to_vec())]);
    let result = push_all(&fake, &[note("n1", "N", vec![image])], &[], &assets);
    let state = fake.state();
    assert_eq!(state.uploads(), [path.as_str()]);
    assert_eq!(result.images, 1);
    let appended = state.appended()[0];
    assert_eq!(appended["type"], "image");
    assert_eq!(appended["image"]["type"], "file_upload");
    assert!(appended["image"]["file_upload"]["id"].as_str().unwrap().starts_with("upload"));
    assert_eq!(appended["image"]["caption"][0]["text"]["content"], "cap");
}

#[test]
fn a_sub_note_is_created_where_its_page_block_sits() {
    let notes = parent_and_child(vec![text_block("before"), page_ref("n2"), text_block("after")]);
    let fake = FakeNotion::default();
    let result = push_all(&fake, &notes, &[], &BTreeMap::new());
    let state = fake.state();
    assert_eq!(state.titles(), ["Parent", "Child"]);
    assert_eq!(state.created()[1]["parent"]["page_id"], state.created()[0]["id"]);
    assert_eq!(state.paragraphs(), ["before", "inner", "after"]);
    assert_eq!(result.pages, 2);
}

#[test]
fn folders_become_pages() {
    let mut inside = note("n1", "Inside", vec![text_block("x")]);
    inside.folder_id = Some("f1".into());
    let fake = FakeNotion::default();
    push_all(&fake, &[inside], &[folder("f1", "Physics", None, 0)], &BTreeMap::new());
    let state = fake.state();
    assert_eq!(state.titles(), ["Physics", "Inside"]);
    assert_eq!(state.created()[1]["parent"]["page_id"], state.created()[0]["id"]);
}

#[test]
fn a_sub_folder_listed_first_still_nests() {
    let folders = [folder("child", "Child", Some("parent"), 0), folder("parent", "Parent", None, 1)];
    let fake = FakeNotion::default();
    push_all(&fake, &[], &folders, &BTreeMap::new());
    let state = fake.state();
    assert_eq!(state.titles(), ["Parent", "Child"]);
    assert_eq!(state.created()[1]["parent"]["page_id"], state.created()[0]["id"]);
}

#[test]
fn a_table_first_in_a_column_goes_in_after_a_placeholder() {
    let (fake, _) = push_blocks(vec![split(vec![table(2)], vec![text_block("right")])]);
    let state = fake.state();
    let column_list = state.appended()[0];
    let first = &column_list["column_list"]["children"][0]["column"]["children"][0];
    assert_eq!(first["type"], "paragraph");
    let later = state.appended().into_iter().find(|c| c["type"] == "table").unwrap();
    assert_eq!(later["table"]["children"].as_array().unwrap().len(), 2);
    assert_eq!(state.deleted(), 1);
}

#[test]
fn a_nested_split_is_laid_out_in_sequence() {
    let inner = split(vec![text_block("a")], vec![text_block("b")]);
    let (fake, result) = push_blocks(vec![split(vec![text_block("left")], vec![inner])]);
    let written = fake.state().paragraphs();
    assert!(written.iter().any(|t| t == "a") && written.iter().any(|t| t == "b"), "{written:?}");
    assert!(!warned(&result.warnings, "partially written"));
}

#[test]
fn only_one_block_per_column_rides_with_the_column_list() {
    let (fake, _) = push_blocks(vec![split(vec![text_block("1"), text_block("2")], vec![text_block("3")])]);
    let state = fake.state();
    for column in state.appended()[0]["column_list"]["children"].as_array().unwrap() {
        assert_eq!(column["column"]["children"].as_array().unwrap().len(), 1);
    }
    assert_eq!(state.paragraphs(), ["1", "3", "2"]);
    assert_eq!(state.deleted(), 0);
}

#[test]
fn a_sub_page_in_a_column_is_created_on_the_page() {
    let notes = parent_and_child(vec![split(vec![page_ref("n2")], vec![text_block("x")])]);
    let fake = FakeNotion::default();
    let result = push_all(&fake, &notes, &[], &BTreeMap::new());
    let state = fake.state();
    assert_eq!(state.created()[1]["parent"]["page_id"], state.created()[0]["id"]);
    assert!(warned(&result.warnings, "column or list"));
}

#[test]
fn a_long_table_sends_rows_past_one_hundred_afterwards() {
    let (fake, _) = push_blocks(vec![table(250)]);
    let state = fake.state();
    assert_eq!(state.appended()[0]["table"]["children"].as_array().unwrap().len(), 100);
    let later: Vec<usize> = state.appends()[1..].iter().map(|(_, c)| c.len()).collect();
    assert_eq!(later, [100, 50]);
}

#[test]
fn a_request_never_holds_more_than_a_thousand_blocks() {
    let (fake, result) = push_blocks((0..30).map(|_| table(100)).collect());
    let state = fake.state();
    for (_, children) in state.appends() {
        let rows = |c: &Value| c["table"]["children"].as_array().map_or(0, Vec::len);
        assert!(children.iter().map(|c| 1 + rows(c)).sum::<usize>() <= 1000);
    }
    assert_eq!(state.appended().len(), 30);
    assert_eq!(result.blocks, 30);
}

#[test]
fn one_refused_block_costs_only_itself() {
    let fake = FakeNotion::default();
    fake.state().refuse = Some(|block| block["paragraph"]["rich_text"][0]["text"]["content"] == json!("bad"));
    let blocks = vec![text_block("a"), text_block("bad"), text_block("c")];
    let result = push_all(&fake, &[note("n1", "N", blocks)], &[], &BTreeMap::new());
    assert_eq!(fake.state().paragraphs(), ["a", "c"]);
    assert!(warned(&result.warnings, "refused a paragraph"));
    assert_eq!((result.notes, result.incomplete), (1, 1));
}

#[test]
fn a_refused_icon_still_creates_the_page() {
    let fake = FakeNotion::default();
    fake.state().refuse_icon = true;
    let mut only = note("n1", "N", vec![text_block("x")]);
    only.emoji = Some("🫠".into());
    let result = push_all(&fake, &[only], &[], &BTreeMap::new());
    assert_eq!(result.pages, 1);
    assert_eq!(fake.state().paragraphs(), ["x"]);
    assert!(warned(&result.warnings, "refused the icon"));
}

#[test]
fn a_note_notion_refused_is_counted_apart() {
    let fake = FakeNotion::default();
    fake.state().refuse_title = Some("Bad");
    let notes = [note("n1", "Good", vec![text_block("x")]), note("n2", "Bad", vec![text_block("y")])];
    let result = push_all(&fake, &notes, &[], &BTreeMap::new());
    assert_eq!((result.notes, result.incomplete), (1, 1));
    assert!(warned(&result.warnings, "could not create page 'Bad'"));
}

#[test]
fn folder_pages_do_not_count_as_notes() {
    let folder = Folder { id: "f1".into(), name: "Folder".into(), parent_id: None, order: 0 };
    let only = Note { folder_id: Some("f1".into()), ..note("n1", "N", vec![text_block("x")]) };
    let result = push_all(&FakeNotion::default(), &[only], &[folder], &BTreeMap::new());
    assert_eq!((result.pages, result.notes, result.incomplete), (2, 1, 0));
}

#[test]
fn a_stop_reaches_the_notes_inside_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.mnemo");
    write_package(&path, &parent_and_child(vec![page_ref("n2")]), &[], &[], &BTreeMap::new(), "t", STAMP).unwrap();
    let fake = FakeNotion::default();
    let mut result = PushResult::default();
    let mut stop = |progress: Progress<'_>| match progress {
        Progress::Item { index: 2, total: 2, title: "Child" } => Err(Error::Cancelled),
        _ => Ok(()),
    };
    let done = push_package(&fake.client(), &path, "root", &PushOptions::default(), &mut result, &mut stop);
    assert!(matches!(done, Err(Error::Cancelled)));
    assert_eq!(fake.state().titles(), ["Parent"]);
}
