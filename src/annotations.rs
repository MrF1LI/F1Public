use anyhow::{Context, Result, ensure};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    NeedsReview,
    AnalyzedSafe,
    PotentialIssue,
    Vulnerability,
    Todo,
    Interesting,
}
#[derive(Clone, Copy, Debug)]
pub enum Popup {
    List(usize),
}
pub const CATEGORIES: [Category; 6] = [
    Category::NeedsReview,
    Category::AnalyzedSafe,
    Category::PotentialIssue,
    Category::Vulnerability,
    Category::Todo,
    Category::Interesting,
];
impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsReview => "Needs Review",
            Self::AnalyzedSafe => "Analyzed / Safe",
            Self::PotentialIssue => "Potential Issue",
            Self::Vulnerability => "Vulnerability",
            Self::Todo => "TODO",
            Self::Interesting => "Interesting",
        }
    }
    pub fn color(self) -> Color {
        match self {
            Self::NeedsReview => Color::Rgb(255, 218, 75),
            Self::AnalyzedSafe => Color::Rgb(95, 215, 132),
            Self::PotentialIssue => Color::Rgb(255, 165, 65),
            Self::Vulnerability => Color::Rgb(255, 100, 115),
            Self::Todo => Color::Rgb(85, 187, 255),
            Self::Interesting => Color::Rgb(211, 124, 255),
        }
    }
    pub fn background(self) -> Color {
        match self {
            Self::NeedsReview => Color::Rgb(65, 55, 22),
            Self::AnalyzedSafe => Color::Rgb(18, 53, 35),
            Self::PotentialIssue => Color::Rgb(69, 41, 20),
            Self::Vulnerability => Color::Rgb(70, 24, 34),
            Self::Todo => Color::Rgb(20, 44, 65),
            Self::Interesting => Color::Rgb(50, 30, 66),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    User,
    Ai,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub category: Category,
    #[serde(default)]
    pub origin: Origin,
    pub start: Position,
    pub end: Position,
    pub quote: String,
    #[serde(default)]
    pub description: String,
    pub source_hash: String,
    pub created_at: String,
    #[serde(skip)]
    pub active: bool,
    #[serde(skip)]
    pub relocated: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Document {
    version: u32,
    file: PathBuf,
    annotations: Vec<Annotation>,
    #[serde(default)]
    undo: Vec<Vec<Annotation>>,
}
pub struct NewAnnotation {
    pub category: Category,
    pub start: Position,
    pub end: Position,
    pub description: String,
    pub origin: Origin,
}

#[derive(Default)]
pub struct Annotations {
    pub items: Vec<Annotation>,
    pub error: Option<String>,
    pub notice: Option<String>,
    root: PathBuf,
    file: PathBuf,
    source_hash: String,
    undo: Vec<Vec<Annotation>>,
    fingerprint: Option<String>,
}
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn offset(code: &[String], pos: Position) -> Option<usize> {
    let line = code.get(pos.line)?;
    let byte = if pos.column == line.chars().count() {
        line.len()
    } else {
        line.char_indices().nth(pos.column)?.0
    };
    Some(
        code.iter()
            .take(pos.line)
            .map(|s| s.len() + 1)
            .sum::<usize>()
            + byte,
    )
}
fn position(code: &[String], mut byte: usize) -> Option<Position> {
    for (i, line) in code.iter().enumerate() {
        if byte <= line.len() {
            ensure_boundary(line, byte)?;
            return Some(Position {
                line: i,
                column: line[..byte].chars().count(),
            });
        }
        byte -= line.len() + 1;
    }
    None
}
fn ensure_boundary(text: &str, byte: usize) -> Option<()> {
    text.is_char_boundary(byte).then_some(())
}
pub fn source_hash(code: &[String]) -> String {
    hash(&code.join("\n"))
}

/// Resolve an exact, unique excerpt using Unicode character coordinates.
pub fn locate(code: &[String], selected: &str) -> Result<(Position, Position)> {
    ensure!(
        !selected.is_empty() && selected.len() <= 32768,
        "Select 1 byte–32 KiB of code"
    );
    let text = code.join("\n");
    let first = text
        .find(selected)
        .context("Code excerpt does not match the source; read the file again")?;
    let step = selected.chars().next().unwrap().len_utf8();
    ensure!(
        !text[first + step..].contains(selected),
        "Code excerpt occurs more than once; include surrounding context"
    );
    Ok((
        position(code, first).context("Invalid excerpt start")?,
        position(code, first + selected.len()).context("Invalid excerpt end")?,
    ))
}

pub fn quote(code: &[String], start: Position, end: Position) -> Option<String> {
    let text = code.join("\n");
    let (a, b) = (offset(code, start)?, offset(code, end)?);
    text.get(a..b).map(str::to_owned)
}
pub fn intersects(a: Position, b: Position, c: Position, d: Position) -> bool {
    a < d && c < b
}
impl Annotations {
    pub fn load(root: &Path, path: &Path, code: &[String]) -> Self {
        let mut state = Self {
            root: root.into(),
            file: path.strip_prefix(root).unwrap_or(path).into(),
            source_hash: hash(&code.join("\n")),
            ..Self::default()
        };
        if let Err(e) = state.read(code) {
            state.error = Some(format!("Annotations: {e:#}"));
        }
        state
    }
    fn target(&self) -> Result<PathBuf> {
        ensure!(
            !self.file.is_absolute()
                && self
                    .file
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_))),
            "File is outside the decompiler root"
        );
        let root = fs::canonicalize(&self.root)?;
        let source = fs::canonicalize(self.root.join(&self.file))?;
        ensure!(
            source.starts_with(&root),
            "Source resolves outside the decompiler root"
        );
        let dir = self.root.join("Annotations");
        if let Ok(meta) = fs::symlink_metadata(&dir) {
            ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "Annotations must be a regular directory"
            );
        }
        let path = dir.join(format!("{}.json", hash(&self.file.to_string_lossy())));
        if let Ok(meta) = fs::symlink_metadata(&path) {
            ensure!(
                meta.is_file() && !meta.file_type().is_symlink(),
                "Annotation data must be a regular JSON file"
            );
        }
        Ok(path)
    }
    fn read(&mut self, code: &[String]) -> Result<()> {
        let path = self.target()?;
        if !path.exists() {
            return Ok(());
        }
        ensure!(
            fs::metadata(&path)?.len() <= 8 * 1024 * 1024,
            "Annotation data exceeds 8 MiB"
        );
        let bytes = fs::read(path)?;
        self.fingerprint = Some(format!("{:x}", Sha256::digest(&bytes)));
        let doc: Document = serde_json::from_slice(&bytes)
            .context("Invalid annotation JSON; repair this file before saving")?;
        ensure!(
            doc.version == 1 && doc.file == self.file,
            "Unsupported annotation format or source mismatch"
        );
        ensure!(doc.annotations.len() <= 1000, "Too many annotations");
        self.items = doc.annotations;
        self.undo = doc.undo;
        ensure!(
            self.undo.len() <= 20 && self.undo.iter().all(|h| h.len() <= 1000),
            "Invalid annotation undo history"
        );
        self.reanchor(code);
        Ok(())
    }
    fn reanchor(&mut self, code: &[String]) {
        let text = code.join("\n");
        let (mut stale, mut relocated) = (0, 0);
        for item in &mut self.items {
            item.active = false;
            item.relocated = false;
            if item.source_hash == self.source_hash
                && !item.quote.is_empty()
                && quote(code, item.start, item.end).as_deref() == Some(item.quote.as_str())
            {
                item.active = true;
                continue;
            }
            if !item.quote.is_empty()
                && let Some(at) = text.find(&item.quote)
                && !text[at + item.quote.chars().next().unwrap().len_utf8()..].contains(&item.quote)
                && let (Some(start), Some(end)) =
                    (position(code, at), position(code, at + item.quote.len()))
            {
                item.start = start;
                item.end = end;
                item.active = true;
                item.relocated = true;
                relocated += 1;
                continue;
            }
            stale += 1;
        }
        if stale > 0 || relocated > 0 {
            self.notice = Some(format!(
                "Annotations: {relocated} relocated · {stale} stale (A to inspect; stale marks are not painted)"
            ));
        }
    }
    fn save(
        &mut self,
        items: &[Annotation],
        history: &[Vec<Annotation>],
        code: &[String],
    ) -> Result<()> {
        ensure!(
            self.error.is_none(),
            "{}",
            self.error.as_deref().unwrap_or_default()
        );
        ensure!(
            self.source_hash == hash(&code.join("\n")),
            "Preview changed; reopen the file before annotating"
        );
        let path = self.target()?;
        let _lock =
            crate::locking::Guard::acquire(&path.parent().unwrap().join(".f1-annotations.lock"))?;
        let current = if path.exists() {
            Some(format!("{:x}", Sha256::digest(fs::read(&path)?)))
        } else {
            None
        };
        ensure!(
            current == self.fingerprint,
            "Annotations changed since they were loaded; reopen the file before saving"
        );
        ensure!(
            fs::metadata(self.root.join(&self.file))?.len() <= 2 * 1024 * 1024,
            "Source changed; reopen it before annotating"
        );
        // Check the disk too: an external Vim edit must never silently attach marks to old coordinates.
        let bytes = fs::read(self.root.join(&self.file))?;
        let text = String::from_utf8(bytes).context("Source is no longer UTF-8")?;
        ensure!(
            normalize(&text) == code,
            "Source changed on disk; reopen it before saving annotations"
        );
        let mut records = items.to_vec();
        for record in &mut records {
            if record.active {
                record.source_hash = self.source_hash.clone();
                record.relocated = false;
            }
        }
        let mut document = Document {
            version: 1,
            file: self.file.clone(),
            annotations: records,
            undo: history.to_vec(),
        };
        let bytes = loop {
            let bytes = serde_json::to_vec_pretty(&document)?;
            if bytes.len() <= 8 * 1024 * 1024 {
                break bytes;
            }
            ensure!(
                !document.undo.is_empty(),
                "Annotations exceed the 8 MiB per-file limit"
            );
            document.undo.remove(0);
        };
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(&path)
            .map_err(|e| e.error)
            .context("Cannot save annotation JSON")?;
        self.fingerprint = Some(format!("{:x}", Sha256::digest(&bytes)));
        Ok(())
    }
    #[cfg(test)]
    pub fn apply(
        &mut self,
        category: Category,
        start: Position,
        end: Position,
        code: &[String],
    ) -> Result<()> {
        self.apply_description(category, start, end, String::new(), code)
    }
    pub fn apply_description(
        &mut self,
        category: Category,
        start: Position,
        end: Position,
        description: String,
        code: &[String],
    ) -> Result<()> {
        self.apply_from(
            NewAnnotation {
                category,
                start,
                end,
                description,
                origin: Origin::User,
            },
            code,
            true,
        )
        .map(|_| ())
    }
    /// Additive creation for API consumers: existing annotations are never replaced.
    pub fn create_description(&mut self, input: NewAnnotation, code: &[String]) -> Result<bool> {
        self.apply_from(input, code, false)
    }
    fn apply_from(&mut self, input: NewAnnotation, code: &[String], replace: bool) -> Result<bool> {
        let NewAnnotation {
            category,
            start,
            end,
            description,
            origin,
        } = input;
        ensure!(description.len() <= 16384, "Description exceeds 16 KiB");
        let selected = quote(code, start, end)
            .filter(|s| !s.is_empty())
            .context("Select some code first")?;
        let mut items = self.items.clone();
        if let Some(existing) = items
            .iter_mut()
            .find(|a| a.active && a.start == start && a.end == end)
        {
            if !replace {
                ensure!(
                    existing.category == category && existing.description == description,
                    "An annotation already exists on this range; existing annotations are preserved"
                );
                return Ok(false);
            }
            existing.category = category;
            existing.description = description;
            existing.origin = origin;
        } else {
            ensure!(items.len() < 1000, "Maximum 1000 annotations per file");
            items.push(Annotation {
                id: items.iter().map(|a| a.id).max().unwrap_or(0) + 1,
                category,
                origin,
                start,
                end,
                quote: selected,
                description,
                source_hash: self.source_hash.clone(),
                created_at: chrono::Utc::now().to_rfc3339(),
                active: true,
                relocated: false,
            });
        }
        self.commit(items, code)?;
        Ok(true)
    }
    fn commit(&mut self, items: Vec<Annotation>, code: &[String]) -> Result<()> {
        let mut history = self.undo.clone();
        if history.len() == 20 {
            history.remove(0);
        }
        history.push(self.items.clone());
        self.save(&items, &history, code)?;
        self.items = items;
        self.undo = history;
        Ok(())
    }
    pub fn remove_range(
        &mut self,
        start: Position,
        end: Position,
        code: &[String],
    ) -> Result<usize> {
        let items: Vec<_> = self
            .items
            .iter()
            .filter(|a| !a.active || !intersects(start, end, a.start, a.end))
            .cloned()
            .collect();
        let count = self.items.len() - items.len();
        if count > 0 {
            self.commit(items, code)?;
        }
        Ok(count)
    }
    pub fn remove(&mut self, index: usize, code: &[String]) -> Result<()> {
        ensure!(index < self.items.len(), "No annotation selected");
        let mut items = self.items.clone();
        items.remove(index);
        self.commit(items, code)
    }
    pub fn undo(&mut self, code: &[String]) -> Result<()> {
        let mut history = self.undo.clone();
        let previous = history
            .pop()
            .context("No annotation change to undo in this file")?;
        self.save(&previous, &history, code)?;
        self.items = previous;
        self.undo = history;
        self.reanchor(code);
        Ok(())
    }
    pub fn category_at(&self, line: usize, column: usize) -> Option<Category> {
        let p = Position { line, column };
        self.items
            .iter()
            .rev()
            .find(|a| a.active && a.start <= p && p < a.end)
            .map(|a| a.category)
    }
}
/// Keep annotation documents reachable after JADX moves a class source file.
/// Excerpts remain evidence: existing reanchoring marks changed excerpts stale.
pub(crate) fn remap_files(
    root: &Path,
    paths: &std::collections::BTreeMap<PathBuf, PathBuf>,
) -> Result<()> {
    let dir = root.join("Annotations");
    if !dir.exists() || paths.is_empty() {
        return Ok(());
    }
    ensure!(
        fs::symlink_metadata(&dir)?.is_dir(),
        "Annotations must be a real directory"
    );
    let _guard = crate::locking::Guard::acquire(&dir.join(".f1-annotations.lock"))?;
    for (old, new) in paths {
        let safe = |p: &Path| {
            !p.is_absolute()
                && p.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        };
        ensure!(safe(old) && safe(new), "Invalid renamed source path");
        let before = dir.join(format!("{}.json", hash(&old.to_string_lossy())));
        if !before.exists() {
            continue;
        }
        let after = dir.join(format!("{}.json", hash(&new.to_string_lossy())));
        ensure!(
            !after.exists(),
            "Annotation destination already exists; original marks retained at {}",
            before.display()
        );
        ensure!(
            fs::symlink_metadata(&before)?.is_file()
                && fs::metadata(&before)?.len() <= 8 * 1024 * 1024,
            "Invalid annotation document"
        );
        let mut doc: Document = serde_json::from_slice(&fs::read(&before)?)?;
        ensure!(
            doc.version == 1 && doc.file == *old,
            "Invalid annotation source reference"
        );
        doc.file = new.clone();
        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
        temp.write_all(&serde_json::to_vec_pretty(&doc)?)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&after).map_err(|e| e.error)?;
        fs::remove_file(before)?;
    }
    Ok(())
}
pub fn normalize(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| {
            l.replace('\t', "    ")
                .chars()
                .filter(|c| !c.is_control())
                .collect()
        })
        .collect()
}
/// Add colored backgrounds/underlines while retaining syntax foreground colors.
pub fn paint(
    line: &Line<'_>,
    row: usize,
    annotations: &Annotations,
    selection: Option<(Position, Position)>,
) -> Line<'static> {
    let relevant: Vec<_> = annotations
        .items
        .iter()
        .filter(|a| {
            a.active
                && a.start.line <= row
                && (a.end.line > row || (a.end.line == row && a.end.column > 0))
        })
        .collect();
    if relevant.is_empty() && selection.is_none() {
        return Line::from(
            line.spans
                .iter()
                .map(|s| Span::styled(s.content.to_string(), s.style))
                .collect::<Vec<_>>(),
        );
    }
    let mut spans: Vec<Span<'static>> = vec![];
    let mut column = 0;
    for span in &line.spans {
        for ch in span.content.chars() {
            let pos = Position { line: row, column };
            let mut style = span.style;
            if let Some(category) = relevant
                .iter()
                .rev()
                .find(|a| a.start <= pos && pos < a.end)
                .map(|a| a.category)
            {
                style = style
                    .bg(category.background())
                    .underline_color(category.color())
                    .add_modifier(Modifier::UNDERLINED);
            }
            if selection.is_some_and(|(start, end)| start <= pos && pos < end) {
                style = style
                    .fg(Color::Rgb(224, 250, 249))
                    .bg(Color::Rgb(29, 78, 84));
            }
            if let Some(last) = spans.last_mut()
                && last.style == style
            {
                last.content.to_mut().push(ch);
            } else {
                spans.push(Span::styled(ch.to_string(), style));
            }
            column += 1;
        }
    }
    if spans.is_empty() {
        let pos = Position {
            line: row,
            column: 0,
        };
        let category = annotations.category_at(row, 0);
        if selection.is_some_and(|(a, b)| a <= pos && pos < b) {
            spans.push(Span::styled(
                " ",
                Style::default().bg(Color::Rgb(29, 78, 84)),
            ));
        } else if let Some(category) = category {
            spans.push(Span::styled(
                " ",
                Style::default()
                    .bg(category.background())
                    .underline_color(category.color())
                    .add_modifier(Modifier::UNDERLINED),
            ));
        }
    }
    Line::from(spans)
}

pub fn character_at_cell(text: &str, cell: usize) -> usize {
    use unicode_width::UnicodeWidthChar;
    let mut width = 0;
    for (i, ch) in text.chars().enumerate() {
        let next = width + ch.width().unwrap_or(0);
        if next > cell {
            return i;
        }
        width = next;
    }
    text.chars().count()
}

#[derive(Debug, Serialize)]
pub struct LocatedAnnotation {
    pub file: PathBuf,
    pub package: String,
    pub active: bool,
    pub relocated: bool,
    #[serde(flatten)]
    pub annotation: Annotation,
}
#[derive(Default, Debug, Serialize)]
pub struct AnnotationListing {
    pub annotations: Vec<LocatedAnnotation>,
    pub limited: bool,
    pub skipped: usize,
}
fn search_label(annotation: &Annotation, package: &str, relative: &Path) -> String {
    format!(
        "● {} · {}/{}:{}{}",
        annotation.category.label(),
        package,
        relative.display(),
        annotation.start.line + 1,
        if annotation.active { "" } else { " [STALE]" }
    )
}
pub fn search_all(
    roots: &[PathBuf],
    query: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> crate::search::Batch {
    let list = list_all(roots, query, cancel);
    let hits = list
        .annotations
        .into_iter()
        .map(|located| {
            let a = located.annotation;
            let relative = roots
                .iter()
                .find_map(|root| located.file.strip_prefix(root).ok());
            let label = search_label(
                &a,
                &located.package,
                relative.unwrap_or_else(|| Path::new(located.file.file_name().unwrap_or_default())),
            );
            let preview = if a.description.is_empty() {
                a.quote
            } else {
                a.description
            };
            let mut hit = crate::search::hit(
                label,
                preview,
                crate::search::Target::Annotation(located.file, a.id),
            );
            hit.annotation = Some(a.category);
            hit
        })
        .collect();
    crate::search::Batch {
        hits,
        limited: list.limited,
        skipped: list.skipped,
    }
}
pub fn list_all(
    roots: &[PathBuf],
    query: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> AnnotationListing {
    use std::sync::atomic::Ordering;
    let mut batch = AnnotationListing::default();
    let mut visited = 0;
    for root in roots {
        let dir = root.join("Annotations");
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            batch.skipped += 1;
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return batch;
            }
            visited += 1;
            if visited > 50_000 {
                batch.limited = true;
                return batch;
            }
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || entry.path().extension().is_none_or(|s| s != "json")
            {
                continue;
            }
            let doc = (|| -> Result<Document> {
                ensure!(
                    entry.metadata()?.len() <= 8 * 1024 * 1024,
                    "Annotations too large"
                );
                let doc: Document = serde_json::from_slice(&fs::read(entry.path())?)?;
                ensure!(
                    doc.version == 1 && doc.annotations.len() <= 1000,
                    "Invalid annotation data"
                );
                ensure!(
                    !doc.file.is_absolute()
                        && doc
                            .file
                            .components()
                            .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "Invalid source path"
                );
                ensure!(
                    entry.file_name().to_string_lossy()
                        == format!("{}.json", hash(&doc.file.to_string_lossy())),
                    "Annotation filename mismatch"
                );
                Ok(doc)
            })();
            let Ok(doc) = doc else {
                batch.skipped += 1;
                continue;
            };
            let path = root.join(&doc.file);
            let items = if fs::metadata(&path).is_ok_and(|m| m.len() <= 2 * 1024 * 1024)
                && fs::canonicalize(&path)
                    .is_ok_and(|p| fs::canonicalize(root).is_ok_and(|r| p.starts_with(r)))
            {
                if let Ok(source) = fs::read_to_string(&path) {
                    Annotations::load(root, &path, &normalize(&source)).items
                } else {
                    doc.annotations
                }
            } else {
                doc.annotations
            };
            for item in items {
                let package = root
                    .parent()
                    .and_then(|p| p.file_name())
                    .unwrap_or_default()
                    .to_string_lossy();
                let label = search_label(&item, &package, &doc.file);
                let preview = if item.description.is_empty() {
                    item.quote.clone()
                } else {
                    item.description.clone()
                };
                if !query.is_empty()
                    && crate::search::column(&format!("{label} {preview} {}", item.quote), query)
                        .is_none()
                {
                    continue;
                }
                batch.annotations.push(LocatedAnnotation {
                    file: path.clone(),
                    package: package.into_owned(),
                    active: item.active,
                    relocated: item.relocated,
                    annotation: item,
                });
                if batch.annotations.len() >= 1000 {
                    batch.limited = true;
                    return batch;
                }
            }
        }
    }
    batch
}
#[cfg(test)]
mod tests {
    use super::*;
    fn at(line: usize, column: usize) -> Position {
        Position { line, column }
    }
    #[test]
    fn persistent_undo_and_stale_writer_rejection() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.join("Main.java");
        fs::write(&path, "class Main {}\n").unwrap();
        let code = normalize("class Main {}\n");
        let mut first = Annotations::load(root, &path, &code);
        let mut stale = Annotations::load(root, &path, &code);
        first
            .apply_description(
                Category::Vulnerability,
                at(0, 0),
                at(0, 5),
                "review this".into(),
                &code,
            )
            .unwrap();
        assert!(
            stale
                .apply(Category::Todo, at(0, 6), at(0, 10), &code)
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        let mut next = Annotations::load(root, &path, &code);
        assert_eq!(next.items.len(), 1);
        next.remove(0, &code).unwrap();
        let mut after_restart = Annotations::load(root, &path, &code);
        assert!(after_restart.items.is_empty());
        after_restart.undo(&code).unwrap();
        assert_eq!(after_restart.items[0].description, "review this");
        assert!(after_restart.items[0].active);
    }
    #[test]
    fn persists_unicode_ranges_per_apk_and_undo_without_source_edits() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("Android/com.example/Decompiler");
        fs::create_dir_all(root.join("sources/pkg")).unwrap();
        let file = root.join("sources/pkg/Main.java");
        let source = "class Main {\n    String token = \"中🔎flag\";\n}\n";
        fs::write(&file, source).unwrap();
        let code = normalize(source);
        let mut data = Annotations::load(&root, &file, &code);
        data.apply(Category::Vulnerability, at(1, 20), at(1, 22), &code)
            .unwrap();
        assert_eq!(data.items[0].quote, "中🔎");
        let saved = Annotations::load(&root, &file, &code);
        assert_eq!(saved.items.len(), 1);
        assert!(saved.items[0].active);
        assert_eq!(saved.items[0].start, at(1, 20));
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        data.apply(Category::Todo, at(1, 20), at(1, 22), &code)
            .unwrap();
        assert_eq!(data.items.len(), 1);
        assert_eq!(data.items[0].category, Category::Todo);
        data.undo(&code).unwrap();
        assert_eq!(data.items[0].category, Category::Vulnerability);
        assert_eq!(data.remove_range(at(1, 19), at(1, 21), &code).unwrap(), 1);
        assert!(Annotations::load(&root, &file, &code).items.is_empty());
        data.undo(&code).unwrap();
        let other = temp.path().join("Android/com.other/Decompiler");
        fs::create_dir_all(other.join("sources/pkg")).unwrap();
        let second = other.join("sources/pkg/Main.java");
        fs::write(&second, source).unwrap();
        assert!(Annotations::load(&other, &second, &code).items.is_empty());
        let json = fs::read_to_string(data.target().unwrap()).unwrap();
        assert!(json.contains("sources/pkg/Main.java"));
        assert!(!json.contains("active"));
        assert_eq!(character_at_cell("中🔎ab", 2), 1);
    }
    #[test]
    fn source_changes_relocate_unique_quotes_but_never_ambiguous_or_stale() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let file = root.join("Main.java");
        fs::write(&file, "header\nunique token\nend").unwrap();
        let code = normalize(&fs::read_to_string(&file).unwrap());
        let mut data = Annotations::load(root, &file, &code);
        data.apply(Category::NeedsReview, at(1, 0), at(1, 12), &code)
            .unwrap();
        fs::write(&file, "new line\nheader\nunique token\nend").unwrap();
        assert!(
            data.apply(Category::Todo, at(0, 0), at(0, 6), &code)
                .is_err()
        );
        let changed = normalize(&fs::read_to_string(&file).unwrap());
        let moved = Annotations::load(root, &file, &changed);
        assert_eq!(moved.items[0].start, at(2, 0));
        assert!(moved.items[0].active && moved.items[0].relocated);
        fs::write(&file, "unique token\nunique token").unwrap();
        let ambiguous =
            Annotations::load(root, &file, &normalize(&fs::read_to_string(&file).unwrap()));
        assert!(!ambiguous.items[0].active);
        assert!(ambiguous.notice.unwrap().contains("1 stale"));
        // Overlapping occurrences count as ambiguous too (aa occurs twice in aaa).
        fs::write(&file, "aa").unwrap();
        let code = normalize("aa");
        let mut overlap = Annotations::load(root, &file, &code);
        overlap.remove(0, &code).unwrap();
        overlap
            .apply(Category::Todo, at(0, 0), at(0, 2), &code)
            .unwrap();
        fs::write(&file, "aaa").unwrap();
        assert!(!Annotations::load(root, &file, &normalize("aaa")).items[0].active);
    }
    #[test]
    fn malformed_json_and_symlinks_are_preserved_and_reported() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let file = root.join("Main.java");
        fs::write(&file, "sample").unwrap();
        let code = normalize("sample");
        let data = Annotations::load(root, &file, &code);
        let target = data.target().unwrap();
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"broken json").unwrap();
        let mut bad = Annotations::load(root, &file, &code);
        assert!(bad.error.is_some());
        assert!(
            bad.apply(Category::Interesting, at(0, 0), at(0, 6), &code)
                .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"broken json");
        #[cfg(unix)]
        {
            fs::remove_file(&target).unwrap();
            std::os::unix::fs::symlink(&file, &target).unwrap();
            let mut linked = Annotations::load(root, &file, &code);
            assert!(linked.error.is_some());
            assert!(
                linked
                    .apply(Category::Todo, at(0, 0), at(0, 6), &code)
                    .is_err()
            );
            assert_eq!(fs::read_to_string(file).unwrap(), "sample");
        }
    }
    #[test]
    fn colors_preserve_syntax_and_exclude_metadata_from_search() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let file = root.join("Main.java");
        fs::write(&file, "public class Main {}").unwrap();
        let code = normalize("public class Main {}");
        let mut data = Annotations::load(root, &file, &code);
        data.apply(Category::Vulnerability, at(0, 7), at(0, 12), &code)
            .unwrap();
        let syntax = crate::highlight::lines(&file, &code);
        let painted = paint(&syntax[0], 0, &data, None);
        assert_eq!(
            painted
                .spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>(),
            code[0]
        );
        assert!(
            painted
                .spans
                .iter()
                .any(|s| s.style.bg == Some(Category::Vulnerability.background()))
        );
        assert!(
            painted
                .spans
                .iter()
                .any(|s| s.style.add_modifier.contains(Modifier::UNDERLINED))
        );
        let batch = crate::search::scan(
            &[root.into()],
            "vulnerability",
            true,
            &std::sync::atomic::AtomicBool::new(false),
        );
        assert!(batch.hits.is_empty());
    }
}
