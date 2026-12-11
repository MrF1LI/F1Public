use super::*;
use crate::{manifest, renames::Graph};
use anyhow::{Context, ensure};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(super) fn library(name: &str) -> bool {
    [
        "android.",
        "androidx.",
        "java.",
        "javax.",
        "kotlin.",
        "kotlinx.",
        "com.google.",
        "org.jetbrains.",
        "org.intellij.",
        "org.apache.",
        "okhttp3.",
        "okio.",
        "retrofit2.",
        "com.squareup.",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}
pub fn build_plan(app: &Application, graph: &Graph, options: &Options) -> Result<Plan> {
    options.validate()?;
    let classes: BTreeMap<_, _> = graph.classes.iter().map(|c| (c.name.as_str(), c)).collect();
    let resolve = |name: &str| -> Option<String> {
        let input = name;
        let file = name
            .strip_prefix("sources/")
            .and_then(|s| s.strip_suffix(".java"))
            .map(|s| s.replace('/', "."));
        let name = file.as_deref().unwrap_or(name);
        classes
            .contains_key(name)
            .then(|| name.to_string())
            .or_else(|| {
                name.split_once('$')
                    .and_then(|(outer, _)| classes.contains_key(outer).then(|| outer.to_string()))
            })
            .or_else(|| {
                graph
                    .classes
                    .iter()
                    .find(|c| c.file.to_string_lossy() == input)
                    .map(|c| c.name.clone())
            })
    };
    let mut seeds = Vec::new();
    let mut methods: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut missing = Vec::new();
    for priority in &options.priorities {
        let (name, method) = priority
            .split_once('#')
            .map_or((priority.as_str(), None), |(a, b)| (a, Some(b)));
        let class =
            resolve(name).with_context(|| format!("Priority class not found in APK: {name}"))?;
        if let Some(method) = method {
            ensure!(
                !method.is_empty(),
                "Method priority requires CLASS#METHOD or CLASS#SIGNATURE"
            );
            methods
                .entry(class.clone())
                .or_default()
                .push(method.into());
        }
        seeds.push((class, 0, "user priority".to_string(), true));
    }
    let xml = std::fs::read_to_string(app.decompiler().join("resources/AndroidManifest.xml"));
    if let Ok(xml) = xml {
        let doc = roxmltree::Document::parse(&xml).context("Invalid decoded manifest")?;
        const ANDROID: &str = "http://schemas.android.com/apk/res/android";
        if let Some(node) = doc.descendants().find(|n| n.has_tag_name("application"))
            && let Some(name) = node.attribute((ANDROID, "name"))
        {
            let full = manifest::full_name(&app.apk.package, name);
            if let Some(class) = resolve(&full) {
                seeds.push((class, 0, "manifest application".into(), false));
            } else {
                missing.push(full);
            }
        }
        let (mut components, _) = manifest::parse(&xml, &Default::default())?;
        components.sort_by_key(|c| {
            let launcher = c.filters.iter().any(|f| {
                f.categories
                    .iter()
                    .any(|s| s == "android.intent.category.LAUNCHER")
            });
            (!launcher, c.exported != "Yes", c.name.clone())
        });
        for component in components {
            let name = component
                .attributes
                .get("targetActivity")
                .unwrap_or(&component.name);
            let name = manifest::full_name(&app.apk.package, name);
            if let Some(class) = resolve(&name) {
                seeds.push((
                    class,
                    0,
                    format!(
                        "manifest {}{}",
                        component.kind,
                        if component.exported == "Yes" {
                            " · exported"
                        } else {
                            ""
                        }
                    ),
                    false,
                ));
            } else {
                missing.push(name);
            }
        }
    } else {
        ensure!(
            !seeds.is_empty(),
            "A decoded manifest or an explicit class priority is required"
        );
    }
    ensure!(
        !seeds.is_empty(),
        "No manifest entry points resolved to decompiled classes; specify --priority CLASS"
    );
    let mut scheduled = BTreeSet::new();
    let mut queue: VecDeque<_> = seeds
        .into_iter()
        .filter(|(name, _, _, _)| scheduled.insert(name.clone()))
        .collect();
    let mut visited = BTreeSet::new();
    let mut tasks = Vec::new();
    let mut limited = false;
    while let Some((name, depth, reason, explicit)) = queue.pop_front() {
        if visited.contains(&name) || (!explicit && !options.include_libraries && library(&name)) {
            continue;
        }
        if tasks.len() >= options.max_classes {
            limited = true;
            break;
        }
        visited.insert(name.clone());
        let cls = classes[name.as_str()];
        if depth < options.max_depth {
            let mut dependencies = cls.dependencies.clone();
            dependencies.sort();
            dependencies.dedup();
            for next in dependencies {
                if classes.contains_key(next.as_str())
                    && !scheduled.contains(&next)
                    && (options.include_libraries || !library(&next))
                {
                    scheduled.insert(next.clone());
                    queue.push_back((next, depth + 1, format!("used by {name}"), false));
                }
            }
        } else if cls
            .dependencies
            .iter()
            .any(|c| !scheduled.contains(c) && (options.include_libraries || !library(c)))
        {
            limited = true;
        }
        tasks.push(Task {
            class: name.clone(),
            file: cls.file.clone(),
            depth,
            reason,
            methods: methods.remove(&name).unwrap_or_default(),
            dependencies: cls
                .dependencies
                .iter()
                .filter_map(|name| classes.get(name.as_str()))
                .filter(|c| options.include_libraries || !library(&c.name))
                .take(64)
                .map(|c| Dependency {
                    class: c.name.clone(),
                    file: c.file.clone(),
                })
                .collect(),
            status: Status::Pending,
            summary: String::new(),
            error: None,
        });
    }
    missing.sort();
    missing.dedup();
    Ok(Plan {
        apk_hash: graph.apk_hash.clone(),
        tasks,
        missing,
        limited,
    })
}
