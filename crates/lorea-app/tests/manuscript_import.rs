//! Manuscript import splitter and store commit. / 旧稿导入切分与入库。

use lorea_app::manuscript_import::{
    ImportPlan, MAX_CHAPTERS, commit, plan_from_extracted, split_chapters,
};
use lorea_import::{ExtractedBlock, ExtractedDocument};
use lorea_store::Store;

fn extracted(text: &str) -> ExtractedDocument {
    ExtractedDocument {
        title: "旧稿".into(),
        blocks: text
            .split("\n\n")
            .map(|part| ExtractedBlock {
                text: part.to_owned(),
                locator: format!("char:{}", part.len()),
                ordinal: 0,
            })
            .collect(),
        warnings: Vec::new(),
        parser_version: "test".into(),
        character_count: text.chars().count(),
        encoding: None,
    }
}

#[test]
fn chinese_numbered_headings_split() {
    let text = "第一章 开始\n\n山间有雾。\n\n第二章 继续\n灯火渐次亮起。";
    let plan = plan_from_extracted("旧稿", &extracted(text)).expect("plan");
    assert_eq!(plan.volume_title, "旧稿");
    assert_eq!(plan.chapters.len(), 2);
    assert_eq!(plan.chapters[0].title, "第一章 开始");
    assert_eq!(plan.chapters[0].body.trim(), "山间有雾。");
    assert_eq!(plan.chapters[1].title, "第二章 继续");
    assert_eq!(plan.chapters[1].body.trim(), "灯火渐次亮起。");
    assert_eq!(plan.chapters[0].char_count(), 5);
}

#[test]
fn markdown_headings_split_and_strip_hashes() {
    let text = "# 序幕\n内容一\n## 第二章 深入\n内容二";
    let plan = plan_from_extracted("旧稿", &extracted(text)).expect("plan");
    let titles: Vec<&str> = plan.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["序幕", "第二章 深入"]);
    assert_eq!(plan.chapters[1].body.trim(), "内容二");
}

#[test]
fn plain_text_becomes_one_chapter_named_after_the_file() {
    let text = "这是一部没有章节标题的旧稿。\n只有连续的正文。";
    let chapters = split_chapters(text, "我的小说").expect("split");
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "我的小说");
    assert!(chapters[0].body.contains("连续的正文"));
}

#[test]
fn prose_starting_with_an_ordinal_is_not_a_heading() {
    let text = "第三章的内容让我彻夜难眠。\n\n第一章 真正的开始\n正文在这里。";
    let plan = plan_from_extracted("旧稿", &extracted(text)).expect("plan");
    let titles: Vec<&str> = plan.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["第一章 真正的开始"]);
    assert!(plan.chapters[0].body.contains("正文在这里"));
}

#[test]
fn consecutive_headings_do_not_create_empty_chapters() {
    let text = "第一章\n第二章 有内容\n正文X";
    let chapters = split_chapters(text, "旧稿").expect("split");
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "第二章 有内容");
}

#[test]
fn english_chapter_headings_split() {
    let text = "Chapter 3: The Beginning\nIt was rain.\nChapter 4\nMore rain.";
    let chapters = split_chapters(text, "novel").expect("split");
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].title, "Chapter 3: The Beginning");
    assert_eq!(chapters[1].title, "Chapter 4");
}

#[test]
fn over_the_chapter_limit_is_rejected() {
    let mut text = String::new();
    for index in 0..=MAX_CHAPTERS {
        text.push_str(&format!("第 {index} 章\n内容{index}\n"));
    }
    let error = split_chapters(&text, "旧稿").expect_err("must reject");
    assert!(error.contains("上限"));
}

#[test]
fn commit_writes_volume_and_chapter_bodies() {
    let dir = std::env::temp_dir().join(format!("lorea-manuscript-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut store = Store::open(dir.join("data.sqlite3")).expect("open store");
    store.create_project("p", "Manuscript").expect("project");

    let plan = ImportPlan {
        volume_title: "导入的旧稿".into(),
        chapters: vec![
            lorea_app::manuscript_import::ManuscriptChapter {
                title: "第一章".into(),
                body: "第一卷的正文。".into(),
            },
            lorea_app::manuscript_import::ManuscriptChapter {
                title: "第二章".into(),
                body: "第二卷的正文。".into(),
            },
        ],
    };
    let written = commit(&mut store, &plan).expect("commit");
    assert_eq!(written, 2);

    let chapters = store.chapters().expect("chapters");
    assert_eq!(chapters.len(), 2);
    let groups = store.chapter_groups().expect("groups");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].title, "导入的旧稿");
    for chapter in &chapters {
        assert_eq!(chapter.group_id.as_deref(), Some(groups[0].id.as_str()));
        let document = store
            .load(&chapter.document_id)
            .expect("load")
            .expect("exists");
        assert!(!document.text.is_empty());
        assert_eq!(document.revision, 1);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
