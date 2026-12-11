//! Demand-driven expression evaluation. No project-wide assignment/token index is built.
use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};
const MAX_DEPTH: usize = 32;
const MAX_EXPRESSION_TOKENS: usize = 256;
const MAX_VALUE_CACHE: usize = 4096;
const SOURCE_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_SOURCE_CACHE_FILES: usize = 64;

pub(super) trait Values {
    fn resolve(&mut self, tokens: &[Token], context: &FileContext) -> Result<Option<String>>;
    fn unresolved(&mut self) {}
}
/// First-pass extraction evaluates literals without consulting definitions.
pub(super) struct Literals;
impl Values for Literals {
    fn resolve(&mut self, tokens: &[Token], context: &FileContext) -> Result<Option<String>> {
        evaluate(tokens, context, |_| Ok(None))
    }
}
/// A class-to-file locator stores no declarations, imports, expressions, or constant values.
#[derive(Default)]
pub(super) struct Index {
    types: HashMap<String, Option<PathBuf>>,
}
impl Index {
    pub fn add(&mut self, file: &File) {
        if file.context.owner.is_empty() {
            return;
        }
        self.types
            .entry(file.context.owner.clone())
            .and_modify(|entry| {
                if entry.as_ref() != Some(&file.context.path) {
                    *entry = None
                }
            })
            .or_insert_with(|| Some(file.context.path.clone()));
    }
    fn file(&self, class: &str) -> Option<&PathBuf> {
        let mut class = class;
        loop {
            if let Some(path) = self.types.get(class) {
                return path.as_ref();
            }
            class = class.rsplit_once('.')?.0;
        }
    }
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct Symbol {
    file: PathBuf,
    name: String,
    fields_only: bool,
}
#[derive(Clone)]
enum Value {
    Missing,
    Unknown,
    Text(String),
}
struct CachedFile {
    file: Arc<File>,
    bytes: usize,
}
pub(super) struct Resolver<'a> {
    root: &'a Path,
    index: &'a Index,
    snapshots: &'a BTreeMap<PathBuf, String>,
    cancel: &'a AtomicBool,
    current: Option<Arc<File>>,
    sources: VecDeque<CachedFile>,
    source_bytes: usize,
    values: HashMap<Symbol, Value>,
    order: VecDeque<Symbol>,
    visiting: HashSet<Symbol>,
    used_sources: BTreeSet<PathBuf>,
    pub incomplete: bool,
}
impl<'a> Resolver<'a> {
    pub fn new(
        root: &'a Path,
        index: &'a Index,
        snapshots: &'a BTreeMap<PathBuf, String>,
        cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            root,
            index,
            snapshots,
            cancel,
            current: None,
            sources: VecDeque::new(),
            source_bytes: 0,
            values: HashMap::new(),
            order: VecDeque::new(),
            visiting: HashSet::new(),
            used_sources: BTreeSet::new(),
            incomplete: false,
        }
    }
    /// The caller already read/hash-checked this file. Arc shares its tokens without copying them.
    pub fn observe(&mut self, file: Arc<File>) {
        self.current = Some(file);
    }
    fn cache_source(&mut self, file: Arc<File>) {
        if let Some(i) = self
            .sources
            .iter()
            .position(|c| c.file.context.path == file.context.path)
        {
            let old = self.sources.remove(i).unwrap();
            self.source_bytes -= old.bytes;
        }
        let bytes = file.code.len()
            + file
                .tokens
                .iter()
                .map(|t| {
                    std::mem::size_of::<Token>()
                        + t.text.len()
                        + t.value.as_ref().map_or(0, String::len)
                })
                .sum::<usize>();
        self.source_bytes = self.source_bytes.saturating_add(bytes);
        self.sources.push_back(CachedFile { file, bytes });
        // An individually large file may occupy the cache alone; the existing per-file read limit applies.
        while self.sources.len() > 1
            && (self.source_bytes > SOURCE_CACHE_BYTES
                || self.sources.len() > MAX_SOURCE_CACHE_FILES)
        {
            let old = self.sources.pop_front().unwrap();
            self.source_bytes -= old.bytes;
        }
    }
    fn source(&mut self, path: &Path) -> Result<Arc<File>> {
        check(self.cancel)?;
        self.used_sources.insert(path.into());
        if let Some(file) = &self.current
            && file.context.path == path
        {
            return Ok(file.clone());
        }
        if let Some(i) = self
            .sources
            .iter()
            .position(|c| c.file.context.path == path)
        {
            let entry = self.sources.remove(i).unwrap();
            let file = entry.file.clone();
            self.sources.push_back(entry);
            return Ok(file);
        }
        let hash = self
            .snapshots
            .get(path)
            .ok_or_else(|| anyhow::anyhow!("Constant source is outside the scan snapshot"))?;
        let file = Arc::new(read_snapshot(self.root, path, hash)?);
        self.cache_source(file.clone());
        Ok(file)
    }
    pub fn used_sources(&self) -> impl Iterator<Item = &PathBuf> {
        self.used_sources.iter()
    }
    fn remember(&mut self, symbol: Symbol, value: Value) {
        if self.values.contains_key(&symbol) {
            return;
        }
        while self.values.len() >= MAX_VALUE_CACHE {
            if let Some(old) = self.order.pop_front() {
                self.values.remove(&old);
            }
        }
        self.order.push_back(symbol.clone());
        self.values.insert(symbol, value);
    }
    fn symbol(&mut self, symbol: Symbol) -> Result<Value> {
        check(self.cancel)?;
        if let Some(value) = self.values.get(&symbol) {
            return Ok(value.clone());
        }
        if self.visiting.len() >= MAX_DEPTH || !self.visiting.insert(symbol.clone()) {
            return Ok(Value::Unknown);
        }
        let result = self.definition(&symbol);
        self.visiting.remove(&symbol);
        let value = result?;
        self.remember(symbol, value.clone());
        Ok(value)
    }
    fn definition(&mut self, symbol: &Symbol) -> Result<Value> {
        let file = self.source(&symbol.file)?;
        let t = &file.tokens;
        let mut expressions = vec![];
        for i in 1..t.len() {
            if t[i].text != "=" {
                continue;
            }
            check(self.cancel)?;
            let start = (0..i)
                .rev()
                .find(|j| matches!(t[*j].text.as_str(), ";" | "{" | "}"))
                .map_or(0, |j| j + 1);
            let name_index = (start..i)
                .rev()
                .find(|j| matches!(t[*j].text.as_str(), "val" | "var") && t[*j].line == t[i].line)
                .map_or(i - 1, |j| j + 1);
            if t[name_index].text != symbol.name {
                continue;
            }
            if symbol.fields_only && !class_scope(t, name_index) {
                continue;
            }
            let Some(end) = (i + 1..t.len()).find(|j| {
                matches!(t[*j].text.as_str(), ";" | "}")
                    || t[*j].line > t[i].line
                        && matches!(
                            t[*j].text.as_str(),
                            "val" | "var" | "const" | "public" | "private" | "fun"
                        )
            }) else {
                return Ok(Value::Unknown);
            };
            let end = (i + 1..end)
                .find(|j| t[*j].line > t[i].line && t[j - 1].text != "+" && t[*j].text != "+")
                .unwrap_or(end);
            if end - i - 1 > MAX_EXPRESSION_TOKENS || expressions.len() >= 16 {
                return Ok(Value::Unknown);
            }
            expressions.push(t[i + 1..end].to_vec());
        }
        if expressions.is_empty() {
            return Ok(Value::Missing);
        }
        let context = file.context.clone();
        // Recursive lookup must not pin a complete source/token stream at every dependency depth.
        drop(file);
        let mut result = None;
        for expression in expressions {
            let value = evaluate(&expression, &context, |name| self.lookup(name, &context))?;
            match (result.as_ref(), value) {
                (_, None) => return Ok(Value::Unknown),
                (Some(previous), Some(value)) if previous != &value => return Ok(Value::Unknown),
                (_, Some(value)) => result = Some(value),
            }
        }
        Ok(result.map_or(Value::Unknown, Value::Text))
    }
    fn lookup(&mut self, name: &str, context: &FileContext) -> Result<Option<String>> {
        if name.len() > 1024 {
            return Ok(None);
        }
        let name = name.strip_prefix("this.").unwrap_or(name);
        if !name.contains('.') {
            let local = self.symbol(Symbol {
                file: context.path.clone(),
                name: name.into(),
                fields_only: false,
            })?;
            match local {
                Value::Text(value) => return Ok(Some(value)),
                Value::Unknown => return Ok(None),
                Value::Missing => {}
            }
            // Java static imports and Kotlin imported properties must identify the owning class.
            for import in &context.imports {
                let (target, alias) = import
                    .split_once(" as ")
                    .unwrap_or((import, import.rsplit('.').next().unwrap_or("")));
                if alias == name
                    && let Some((class, field)) = target.rsplit_once('.')
                {
                    return self.class_field(class, field, context);
                }
                if let Some(class) = import.strip_suffix(".*")
                    && self.index.file(class).is_some()
                {
                    return self.class_field(class, name, context);
                }
            }
            return self.class_field(&context.owner, name, context);
        }
        let (class, field) = name.rsplit_once('.').unwrap();
        self.class_field(class, field, context)
    }
    fn class_field(
        &mut self,
        class: &str,
        field: &str,
        context: &FileContext,
    ) -> Result<Option<String>> {
        let class = if class == "Companion" {
            context.owner.clone()
        } else {
            qualify_class(class, context)
        };
        let Some(path) = self.index.file(&class).cloned() else {
            return Ok(None);
        };
        let result = self.symbol(Symbol {
            file: path,
            name: field.into(),
            fields_only: true,
        })?;
        Ok(match result {
            Value::Text(value) => Some(value),
            Value::Missing | Value::Unknown => None,
        })
    }
}
impl Values for Resolver<'_> {
    fn resolve(&mut self, tokens: &[Token], context: &FileContext) -> Result<Option<String>> {
        check(self.cancel)?;
        evaluate(tokens, context, |name| self.lookup(name, context))
    }
    fn unresolved(&mut self) {
        self.incomplete = true;
    }
}
fn qualify_class(class: &str, context: &FileContext) -> String {
    let (head, tail) = class.split_once('.').unwrap_or((class, ""));
    for import in &context.imports {
        let (target, alias) = import
            .split_once(" as ")
            .unwrap_or((import, import.rsplit('.').next().unwrap_or("")));
        if alias == head {
            return if tail.is_empty() {
                target.into()
            } else {
                format!("{target}.{tail}")
            };
        }
    }
    if class.starts_with(&format!("{}.", context.owner))
        || class == context.owner
        || class.chars().next().is_some_and(char::is_lowercase) && class.contains('.')
    {
        return class.into();
    }
    let package = context.owner.rsplit_once('.').map_or("", |p| p.0);
    if package.is_empty() {
        class.into()
    } else {
        format!("{package}.{class}")
    }
}
/// Fields occupy class/object bodies; nested method/initializer bodies are not external fields.
fn class_scope(tokens: &[Token], at: usize) -> bool {
    let mut stack = vec![];
    let mut pending = false;
    for (i, token) in tokens.iter().enumerate().take(at) {
        if matches!(token.text.as_str(), "class" | "interface" | "object")
            && (i == 0 || tokens[i - 1].text != ".")
            && tokens.get(i + 1).is_some_and(|t| {
                t.text
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            })
        {
            pending = true
        }
        match token.text.as_str() {
            "{" => {
                stack.push(pending);
                pending = false
            }
            "}" => {
                stack.pop();
                pending = false
            }
            ";" => pending = false,
            _ => {}
        }
    }
    stack.last().copied().unwrap_or(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caches_evict_and_recompute_without_losing_resolved_values() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir(root.join("sources")).unwrap();
        let mut snapshots = BTreeMap::new();
        let mut index = Index::default();
        for i in 0..MAX_SOURCE_CACHE_FILES + 5 {
            let path = PathBuf::from(format!("sources/Paths{i}.java"));
            std::fs::write(
                root.join(&path),
                format!("class Paths{i} {{ static final String ROUTE = \"v1/{i}\"; }}\n"),
            )
            .unwrap();
            let file = load_file(root, &path).unwrap();
            index.add(&file);
            snapshots.insert(path, file.hash);
        }
        let cancel = AtomicBool::new(false);
        let mut resolver = Resolver::new(root, &index, &snapshots, &cancel);
        let context = FileContext {
            path: "sources/Api.java".into(),
            owner: "Api".into(),
            imports: vec![],
        };
        for i in 0..MAX_SOURCE_CACHE_FILES + 5 {
            assert_eq!(
                resolver
                    .class_field(&format!("Paths{i}"), "ROUTE", &context)
                    .unwrap(),
                Some(format!("v1/{i}"))
            );
        }
        assert!(resolver.sources.len() <= MAX_SOURCE_CACHE_FILES);
        for i in 0..MAX_VALUE_CACHE + 5 {
            resolver.remember(
                Symbol {
                    file: "sources/unused.java".into(),
                    name: format!("unused{i}"),
                    fields_only: true,
                },
                Value::Missing,
            );
        }
        assert!(resolver.values.len() <= MAX_VALUE_CACHE);
        assert_eq!(
            resolver
                .class_field("Paths0", "ROUTE", &context)
                .unwrap()
                .as_deref(),
            Some("v1/0")
        );
        assert!(!resolver.incomplete);
    }
}
