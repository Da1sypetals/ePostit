use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use ulid::Ulid;

const FOLDER_META_FILE: &str = "folder.toml";

#[derive(Debug, Serialize, Deserialize)]
struct FrontMatter {
    title: String,
    created: DateTime<Local>,
    archived: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct FolderMeta {
    title: String,
    created: DateTime<Local>,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: String,
    pub title: String,
    pub created: DateTime<Local>,
    pub modified: DateTime<Local>,
    pub path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub created: DateTime<Local>,
    pub modified: DateTime<Local>,
    pub archived: bool,
    pub folder_id: Option<String>,
    pub path: PathBuf,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        fs::create_dir_all(&dir).expect("create notes dir");
        Self { dir }
    }

    /// 扫描目录加载全部文件夹与笔记的元数据
    pub fn scan(&self) -> (Vec<Folder>, Vec<Note>) {
        let mut folders = Vec::new();
        let mut notes = Vec::new();
        let entries = fs::read_dir(&self.dir).expect("read notes dir");
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_ignored_entry(name) {
                continue;
            }
            if path.is_dir() {
                let (folder, folder_notes) = scan_folder(&path, name);
                folders.push(folder);
                notes.extend(folder_notes);
            } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
                notes.push(read_note(&path, None));
            }
        }
        (folders, notes)
    }

    /// 在顶层新建一条 Untitled 笔记并写入文件
    pub fn create(&self) -> Note {
        self.create_at(&self.dir, None)
    }

    /// 在指定文件夹内新建一条 Untitled 笔记并写入文件
    pub fn create_in_folder(&self, folder: &Folder) -> Note {
        self.create_at(&folder.path, Some(folder.id.clone()))
    }

    fn create_at(&self, dir: &Path, folder_id: Option<String>) -> Note {
        let id = Ulid::generate().to_string();
        let path = dir.join(format!("{id}.md"));
        let title = "Untitled".to_string();
        let created = Local::now();
        write_note(&path, &title, created, false, "");
        Note {
            id,
            title,
            created,
            modified: created,
            archived: false,
            folder_id,
            path,
        }
    }

    /// 新建一个文件夹目录并写入 folder.toml
    pub fn create_folder(&self, title: &str) -> Folder {
        let id = Ulid::generate().to_string();
        let path = self.dir.join(&id);
        fs::create_dir_all(&path).expect("create folder dir");
        let created = Local::now();
        let title = title.to_string();
        write_folder_meta(&path.join(FOLDER_META_FILE), &title, created);
        Folder {
            id,
            title,
            created,
            modified: created,
            path,
        }
    }

    pub fn body(&self, note: &Note) -> String {
        let text = fs::read_to_string(&note.path).expect("read note body");
        let (_, body) = split_front_matter(&text).expect("note front matter");
        body.to_string()
    }

    /// 保存正文与标题,mtime 随之更新
    pub fn save(&self, note: &mut Note, body: &str) {
        write_note(&note.path, &note.title, note.created, note.archived, body);
        note.modified = Local::now();
    }

    /// 改名只改写 front matter,不动正文
    pub fn rename(&self, note: &mut Note, title: &str) {
        let body = self.body(note);
        note.title = title.to_string();
        write_note(&note.path, &note.title, note.created, note.archived, &body);
    }

    /// 文件夹改名只改写 folder.toml,不改目录名
    pub fn rename_folder(&self, folder: &mut Folder, title: &str) {
        folder.title = title.to_string();
        write_folder_meta(&folder.path.join(FOLDER_META_FILE), &folder.title, folder.created);
    }

    /// 移动笔记到目标文件夹或顶层(None),归档笔记禁止移入文件夹
    pub fn move_note(&self, note: &mut Note, target_folder: Option<&Folder>) {
        if note.archived && target_folder.is_some() {
            panic!("archived note cannot be moved into folder");
        }
        let target_id = target_folder.map(|f| f.id.clone());
        if note.folder_id == target_id {
            return;
        }
        let target_dir = target_folder.map_or(self.dir.as_path(), |f| f.path.as_path());
        let new_path = target_dir.join(format!("{}.md", note.id));
        fs::rename(&note.path, &new_path).expect("move note");
        note.path = new_path;
        note.folder_id = target_id;
    }

    /// 切换归档状态;文件夹内的笔记归档时同步移动到顶层
    pub fn set_archived(&self, note: &mut Note, archived: bool) {
        let body = self.body(note);
        if archived && note.folder_id.is_some() {
            let new_path = self.dir.join(format!("{}.md", note.id));
            write_note(&new_path, &note.title, note.created, true, &body);
            fs::remove_file(&note.path).expect("remove original note after archive");
            note.path = new_path;
            note.folder_id = None;
            note.archived = true;
            return;
        }
        note.archived = archived;
        write_note(&note.path, &note.title, note.created, archived, &body);
    }

    /// 删除笔记,移入 .trash 目录
    pub fn trash(&self, note: &Note) {
        let trash = self.dir.join(".trash");
        fs::create_dir_all(&trash).expect("create trash dir");
        let target = trash.join(format!("{}.md", note.id));
        fs::rename(&note.path, target).expect("trash note");
    }

    /// 把文件夹外壳移入 .trash(调用方需先移出或删除内部全部笔记)
    pub fn trash_folder_shell(&self, folder: &Folder) {
        let trash = self.dir.join(".trash");
        fs::create_dir_all(&trash).expect("create trash dir");
        let target = trash.join(&folder.id);
        fs::rename(&folder.path, target).expect("trash folder");
    }
}

fn is_ignored_entry(name: &str) -> bool {
    name.starts_with('.') || name.ends_with(".tmp")
}

fn scan_folder(dir: &Path, id: &str) -> (Folder, Vec<Note>) {
    let meta_path = dir.join(FOLDER_META_FILE);
    let meta_text = fs::read_to_string(&meta_path).expect("read folder.toml");
    let meta: FolderMeta = toml::from_str(&meta_text).expect("parse folder.toml");
    let mut notes = Vec::new();
    let entries = fs::read_dir(dir).expect("read folder dir");
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if is_ignored_entry(name) || name == FOLDER_META_FILE {
            continue;
        }
        if path.is_dir() {
            panic!("nested folder is not allowed: {}", path.display());
        }
        if path.extension().and_then(|e| e.to_str()) == Some("md") {
            let note = read_note(&path, Some(id.to_string()));
            if note.archived {
                panic!("archived note cannot reside inside folder: {}", path.display());
            }
            notes.push(note);
        }
    }
    let modified = notes
        .iter()
        .map(|n| n.modified)
        .max()
        .unwrap_or(meta.created);
    let folder = Folder {
        id: id.to_string(),
        title: meta.title,
        created: meta.created,
        modified,
        path: dir.to_path_buf(),
    };
    (folder, notes)
}

fn read_note(path: &Path, folder_id: Option<String>) -> Note {
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .expect("note filename")
        .to_string();
    let meta = fs::metadata(path).expect("note metadata");
    let modified = meta.modified().map(to_local).expect("note mtime");
    let text = fs::read_to_string(path).expect("read note");
    let (yaml, _) = split_front_matter(&text).expect("note front matter");
    let fm: FrontMatter = serde_yml::from_str(yaml).expect("parse note front matter");
    Note {
        id,
        title: fm.title,
        created: fm.created,
        modified,
        archived: fm.archived,
        folder_id,
        path: path.to_path_buf(),
    }
}

fn to_local(t: SystemTime) -> DateTime<Local> {
    DateTime::<Local>::from(t)
}

/// 把文件内容分成 front matter YAML 与正文;文件不以 --- 开头时返回 None
fn split_front_matter(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text.strip_prefix("---")?;
    let rest = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))?;
    for (idx, _) in rest.match_indices("\n---") {
        let after = &rest[idx + 4..];
        let valid_close = after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n");
        if valid_close {
            let body = after
                .strip_prefix('\n')
                .or_else(|| after.strip_prefix("\r\n"))
                .unwrap_or(after);
            return Some((&rest[..idx], body));
        }
    }
    None
}

/// 先写临时文件再 rename,避免写一半留下损坏的笔记
fn write_note(path: &Path, title: &str, created: DateTime<Local>, archived: bool, body: &str) {
    let fm = serde_yml::to_string(&FrontMatter {
        title: title.to_string(),
        created,
        archived,
    })
    .expect("serialize front matter");
    let text = format!("---\n{}\n---\n{body}", fm.trim_end());
    let tmp = path.with_extension("md.tmp");
    fs::write(&tmp, text).expect("write note tmp");
    fs::rename(&tmp, path).expect("commit note write");
}

fn write_folder_meta(path: &Path, title: &str, created: DateTime<Local>) {
    let text = toml::to_string_pretty(&FolderMeta {
        title: title.to_string(),
        created,
    })
    .expect("serialize folder.toml");
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).expect("write folder.toml tmp");
    fs::rename(&tmp, path).expect("commit folder.toml write");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/test-notes")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn create_scan_roundtrip() {
        let dir = dir("create_scan_roundtrip");
        let store = Store::new(dir.clone());
        let note = store.create();
        assert!(note.path.exists());
        assert_eq!(note.title, "Untitled");
        assert!(note.folder_id.is_none());

        let (folders, notes) = store.scan();
        assert!(folders.is_empty());
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, note.id);
        assert_eq!(notes[0].title, "Untitled");
        assert!(notes[0].folder_id.is_none());
        assert_eq!(store.body(&notes[0]), "");
    }

    #[test]
    fn duplicate_titles_have_distinct_files() {
        let dir = dir("duplicate_titles");
        let store = Store::new(dir.clone());
        let mut a = store.create();
        let mut b = store.create();
        store.rename(&mut a, "Same Name");
        store.rename(&mut b, "Same Name");
        assert_ne!(a.path, b.path);

        let (_, notes) = store.scan();
        let titles: Vec<_> = notes.iter().map(|n| n.title.clone()).collect();
        assert_eq!(titles, vec!["Same Name", "Same Name"]);
    }

    #[test]
    fn rename_keeps_filename_and_body() {
        let dir = dir("rename");
        let store = Store::new(dir.clone());
        let mut note = store.create();
        store.save(&mut note, "body stays");
        let path = note.path.clone();
        store.rename(&mut note, "新标题");

        assert_eq!(note.path, path);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("title: 新标题"));
        assert!(text.ends_with("body stays"));
        assert_eq!(store.body(&note), "body stays");
    }

    #[test]
    fn trash_moves_file_out_of_scan() {
        let dir = dir("trash");
        let store = Store::new(dir.clone());
        let note = store.create();
        store.trash(&note);

        let (_, notes) = store.scan();
        assert!(notes.is_empty());
        assert!(dir.join(".trash").join(format!("{}.md", note.id)).exists());
    }

    #[test]
    fn save_overwrites_body() {
        let dir = dir("save");
        let store = Store::new(dir.clone());
        let mut note = store.create();
        store.save(&mut note, "first");
        store.save(&mut note, "second");
        assert_eq!(store.body(&note), "second");
    }

    #[test]
    fn archive_roundtrip() {
        let dir = dir("archive_roundtrip");
        let store = Store::new(dir.clone());
        let mut note = store.create();
        store.save(&mut note, "keep me");
        store.set_archived(&mut note, true);
        assert!(note.archived);

        let (_, mut notes) = store.scan();
        assert!(notes[0].archived);
        assert_eq!(store.body(&notes[0]), "keep me");

        store.set_archived(&mut notes[0], false);
        assert!(!store.scan().1[0].archived);
    }

    #[test]
    fn folder_create_rename_move_and_archive_to_top_level() {
        let dir = dir("folder_ops");
        let store = Store::new(dir.clone());
        let mut folder = store.create_folder("Work");
        let folder_path = folder.path.clone();
        store.rename_folder(&mut folder, "Projects");
        assert_eq!(folder.path, folder_path);

        let mut note = store.create_in_folder(&folder);
        store.save(&mut note, "inside folder");
        assert_eq!(note.folder_id.as_deref(), Some(folder.id.as_str()));

        let (folders, notes) = store.scan();
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].title, "Projects");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].folder_id.as_deref(), Some(folder.id.as_str()));

        // 归档文件夹内笔记时自动移到顶层,取消归档后仍留在顶层
        store.set_archived(&mut note, true);
        assert!(note.archived);
        assert!(note.folder_id.is_none());
        assert!(dir.join(format!("{}.md", note.id)).exists());
        assert!(!folder.path.join(format!("{}.md", note.id)).exists());

        store.set_archived(&mut note, false);
        assert!(!note.archived);
        assert!(note.folder_id.is_none());

        // 移入再移出文件夹
        store.move_note(&mut note, Some(&folder));
        assert_eq!(note.folder_id.as_deref(), Some(folder.id.as_str()));
        assert!(folder.path.join(format!("{}.md", note.id)).exists());

        store.move_note(&mut note, None);
        assert!(note.folder_id.is_none());
        assert!(dir.join(format!("{}.md", note.id)).exists());

        store.trash_folder_shell(&folder);
        assert!(store.scan().0.is_empty());
        assert!(dir.join(".trash").join(&folder.id).exists());
    }
}
