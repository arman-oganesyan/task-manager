//! What model a process has loaded: its weight files tell where the model
//! lives, and the files next to them (config.json, the model card, the
//! shard index, the GGUF header) tell what it is.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct LoadedModel {
    /// The model's own name: from its card or header, else the repository or folder.
    pub name: String,
    /// "Org/Name" on Hugging Face (from the cache layout or the folder).
    pub repo: Option<String>,
    pub base_model: Option<String>,
    /// First sentences of the model card.
    pub description: Option<String>,
    /// What it does: "генерация текста", "распознавание речи"…
    pub task: Option<String>,
    /// "safetensors", "MLX", "GGUF", "PyTorch", "ONNX", "Core ML"…
    pub format: String,
    pub architecture: Option<String>,
    /// "30B-A3B", "8B": as the authors label it.
    pub size_label: Option<String>,
    /// Estimated from the weights when nobody labelled it.
    pub parameters: Option<u64>,
    /// "BF16, без сжатия", "4 бит (MLX, группа 64)", "Q6_K"…
    pub precision: Option<String>,
    pub quantized: bool,
    pub context: Option<u64>,
    pub layers: Option<u64>,
    pub experts: Option<u64>,
    pub experts_active: Option<u64>,
    pub license: Option<String>,
    /// The folder (or single file) the model lives in.
    pub path: String,
    /// All weight files of the model on disk.
    pub disk_size: u64,
    pub files_total: usize,
    /// Weight files the process holds open now.
    pub files_open: usize,
    pub open_paths: Vec<String>,
    /// How it was found: "open" (weights open now), "earlier" (this process
    /// had them open), "command", "env", "code" (a path in its source).
    pub source: String,
    /// The variable or source file that names it.
    pub source_detail: Option<String>,
}

/// Where else a process may name its model besides open weight files.
pub struct Hints<'a> {
    pub pid: u32,
    pub start: u64,
    pub command: &'a str,
    /// "KEY=value" pairs; readable for the user's own processes only.
    pub environ: &'a [String],
    pub cwd: Option<&'a str>,
}

/// Descriptions by model root, refreshed when the root's files change.
#[derive(Default)]
pub struct ModelCache {
    entries: Mutex<HashMap<PathBuf, (Option<SystemTime>, LoadedModel)>>,
    /// Models a process had open: weights are often read and closed.
    seen: Mutex<HashMap<(u32, u64), Vec<PathBuf>>>,
    /// Model paths found in a process's source code, read once per process.
    code: Mutex<HashMap<(u32, u64), Vec<(PathBuf, String)>>>,
}

const WEIGHT_EXTENSIONS: &[&str] = &[
    "safetensors",
    "gguf",
    "ggml",
    "bin",
    "npz",
    "mlmodel",
    "mlpackage",
    "onnx",
    "pt",
    "pth",
    "ckpt",
    "tflite",
];

/// Models behind the open weight files, then those the process opened
/// before, names in its command line or environment, or uses in its code.
pub fn describe(open_models: &[String], hints: &Hints, cache: &ModelCache) -> Vec<LoadedModel> {
    let mut found: Vec<(PathBuf, Vec<String>, &'static str, Option<String>)> = Vec::new();
    let mut add =
        |root: PathBuf, open: Option<String>, source: &'static str, detail: Option<String>| {
            if let Some(entry) = found.iter_mut().find(|(r, ..)| *r == root) {
                entry.1.extend(open);
            } else {
                found.push((root, open.into_iter().collect(), source, detail));
            }
        };
    for path in open_models {
        add(root_of(Path::new(path)), Some(path.clone()), "open", None);
    }
    let key = (hints.pid, hints.start);
    if let Ok(mut seen) = cache.seen.lock() {
        if seen.len() > 256 {
            seen.clear();
        }
        let roots = seen.entry(key).or_default();
        for path in open_models {
            let root = root_of(Path::new(path));
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        for root in roots.clone() {
            add(root, None, "earlier", None);
        }
    }
    for root in command_models(hints.command) {
        add(root, None, "command", None);
    }
    for pair in hints.environ {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        for root in command_models(&format!("env {value}")) {
            add(root, None, "env", Some(name.to_string()));
        }
    }
    let code = {
        let cached = cache.code.lock().ok().and_then(|c| c.get(&key).cloned());
        cached.unwrap_or_else(|| {
            let scanned = code_models(hints.command, hints.cwd);
            if let Ok(mut c) = cache.code.lock() {
                if c.len() > 256 {
                    c.clear();
                }
                c.insert(key, scanned.clone());
            }
            scanned
        })
    };
    for (root, file) in code {
        add(root, None, "code", Some(file));
    }
    let mut out: Vec<LoadedModel> = found
        .into_iter()
        .map(|(root, open, source, detail)| {
            let mut model = cache.get(&root);
            model.files_open = open.len();
            model.open_paths = open;
            model.source = source.to_string();
            model.source_detail = detail;
            model
        })
        .collect();
    // Weights open now first, then the biggest.
    out.sort_by(|a, b| {
        (b.files_open > 0)
            .cmp(&(a.files_open > 0))
            .then(b.disk_size.cmp(&a.disk_size))
    });
    out.truncate(4);
    out
}

/// Model folders written into a Python program and the modules it imports
/// from its own project ("MODEL_DIR = Path(os.environ.get(..., '/…/my-model'))").
fn code_models(command: &str, cwd: Option<&str>) -> Vec<(PathBuf, String)> {
    let Some(script) = command
        .split_whitespace()
        .skip(1)
        .find(|a| a.ends_with(".py"))
        .map(|a| match (Path::new(a).is_absolute(), cwd) {
            (false, Some(cwd)) => Path::new(cwd).join(a),
            _ => PathBuf::from(a),
        })
    else {
        return Vec::new();
    };
    let Some(dir) = script.parent() else {
        return Vec::new();
    };
    // The project: the nearest folder up with .git or pyproject.toml.
    let root = dir
        .ancestors()
        .take(4)
        .find(|d| d.join(".git").exists() || d.join("pyproject.toml").is_file())
        .unwrap_or(dir)
        .to_path_buf();
    let mut files = vec![script.clone()];
    let source = read_small(&script).unwrap_or_default();
    for module in imported_modules(&source).into_iter().take(12) {
        if let Some(found) = find_module(&root, &module) {
            if !files.contains(&found) {
                files.push(found);
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out: Vec<(PathBuf, String)> = Vec::new();
    for file in files.iter().take(10) {
        let Some(text) = read_small(file) else {
            continue;
        };
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for literal in string_literals(&text) {
            let candidates = if literal.starts_with('/') || literal.starts_with("~/") {
                command_models(&format!("x {literal}"))
            } else if literal.matches('/').count() == 1 {
                let (org, repo) = literal.split_once('/').unwrap_or_default();
                hf_snapshot(&home, org, repo).into_iter().collect()
            } else {
                Vec::new()
            };
            for root in candidates {
                if !out.iter().any(|(r, _)| *r == root) {
                    out.push((root, name.clone()));
                }
            }
        }
    }
    out.truncate(4);
    out
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= 512 * 1024).then(|| std::fs::read_to_string(path).ok())?
}

/// "from text_filter import X", "import a.b" -> "text_filter", "a/b".
fn imported_modules(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in source.lines() {
        let line = line.trim();
        let module = if let Some(rest) = line.strip_prefix("from ") {
            rest.split_whitespace().next()
        } else if let Some(rest) = line.strip_prefix("import ") {
            rest.split([' ', ',']).next()
        } else {
            None
        };
        if let Some(m) = module.filter(|m| !m.starts_with('.') && !m.is_empty()) {
            let path = m.replace('.', "/");
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// A module of the project itself (not an installed package).
fn find_module(root: &Path, module: &str) -> Option<PathBuf> {
    const SKIP: &[&str] = &[
        ".venv",
        "venv",
        ".git",
        "node_modules",
        "site-packages",
        "__pycache__",
        ".tox",
        "build",
        "dist",
    ];
    let mut stack = vec![(root.to_path_buf(), 0)];
    let mut visited = 0;
    while let Some((dir, depth)) = stack.pop() {
        visited += 1;
        if visited > 400 {
            return None;
        }
        for candidate in [
            dir.join(format!("{module}.py")),
            dir.join(module).join("__init__.py"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if depth >= 3 {
            continue;
        }
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    None
}

/// Text between matching quotes on one line, without escapes or formatting.
fn string_literals(source: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find(['"', '\'']) {
            let quote = rest.as_bytes()[start] as char;
            let after = &rest[start + 1..];
            let Some(end) = after.find(quote) else { break };
            let literal = &after[..end];
            if literal.len() >= 3 && literal.len() <= 400 && !literal.contains('{') {
                out.push(literal);
            }
            rest = &after[end + 1..];
        }
    }
    out
}

impl ModelCache {
    fn get(&self, root: &Path) -> LoadedModel {
        let stamp = std::fs::metadata(root).and_then(|m| m.modified()).ok();
        if let Ok(entries) = self.entries.lock() {
            if let Some((when, model)) = entries.get(root) {
                if *when == stamp {
                    return model.clone();
                }
            }
        }
        let model = read_model(root);
        if let Ok(mut entries) = self.entries.lock() {
            if entries.len() > 64 {
                entries.clear();
            }
            entries.insert(root.to_path_buf(), (stamp, model.clone()));
        }
        model
    }
}

/// The folder a weight file belongs to; GGUF files and Ollama blobs stand alone.
fn root_of(path: &Path) -> PathBuf {
    let ext = extension(path);
    if ext == "gguf" || is_ollama_blob(path) {
        // Split GGUF ("name-00001-of-00003.gguf") is one model.
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if let Some(stem) = split_stem(name) {
            return path.with_file_name(format!("{stem}.gguf"));
        }
        return path.to_path_buf();
    }
    let Some(dir) = path.parent() else {
        return path.to_path_buf();
    };
    // Diffusers keep each component (unet, vae, text_encoder) in a subfolder.
    if let Some(parent) = dir.parent() {
        if parent.join("model_index.json").is_file() {
            return parent.to_path_buf();
        }
    }
    dir.to_path_buf()
}

fn split_stem(name: &str) -> Option<&str> {
    let base = name.strip_suffix(".gguf")?;
    let (stem, tail) = base.rsplit_once("-of-")?;
    let (stem, index) = stem.rsplit_once('-')?;
    (tail.len() == 5
        && index.len() == 5
        && tail
            .bytes()
            .chain(index.bytes())
            .all(|b| b.is_ascii_digit()))
    .then_some(stem)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_ollama_blob(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains("/.ollama/models/blobs/sha256")
}

/// Model folders, GGUF files and Hugging Face ids given as arguments
/// (`--model ~/models/x`, `mlx_lm.server --model mlx-community/Qwen3-8B-4bit`).
fn command_models(command: &str) -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = Vec::new();
    for arg in command.split_whitespace().skip(1) {
        let arg = arg.split_once('=').map(|(_, v)| v).unwrap_or(arg);
        let arg = arg.trim_matches(|c| c == '"' || c == '\'');
        if arg.len() < 3 || arg.starts_with('-') {
            continue;
        }
        let expanded = arg
            .strip_prefix("~/")
            .map(|r| format!("{home}/{r}"))
            .unwrap_or(arg.to_string());
        let path = Path::new(&expanded);
        if path.is_absolute() {
            if path.is_file() && (extension(path) == "gguf") {
                out.push(root_of(path));
            } else if path.is_dir() && is_model_dir(path) {
                out.push(path.to_path_buf());
            }
            continue;
        }
        // "org/name": a Hugging Face repository already in the local cache.
        let parts: Vec<&str> = arg.split('/').collect();
        if parts.len() == 2
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            })
        {
            if let Some(dir) = hf_snapshot(&home, parts[0], parts[1]) {
                out.push(dir);
            }
        }
    }
    out.dedup();
    out
}

fn is_model_dir(dir: &Path) -> bool {
    if dir.join("model_index.json").is_file() {
        return true;
    }
    let has_config = dir.join("config.json").is_file();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    has_config
        && entries
            .flatten()
            .take(500)
            .any(|e| WEIGHT_EXTENSIONS.contains(&extension(&e.path()).as_str()))
}

fn hf_snapshot(home: &str, org: &str, name: &str) -> Option<PathBuf> {
    let hub = std::env::var("HF_HUB_CACHE")
        .ok()
        .or_else(|| std::env::var("HF_HOME").ok().map(|h| format!("{h}/hub")))
        .unwrap_or_else(|| format!("{home}/.cache/huggingface/hub"));
    let snapshots = Path::new(&hub)
        .join(format!("models--{org}--{name}"))
        .join("snapshots");
    std::fs::read_dir(snapshots)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

fn read_model(root: &Path) -> LoadedModel {
    let mut model = LoadedModel {
        path: root.to_string_lossy().into_owned(),
        ..Default::default()
    };
    model.repo = repo_from_path(root);
    if root.is_file() || is_ollama_blob(root) {
        read_single_file(root, &mut model);
    } else {
        read_folder(root, &mut model);
    }
    if model.name.is_empty() {
        model.name = model
            .repo
            .as_deref()
            .and_then(|r| r.rsplit('/').next())
            .map(str::to_string)
            .or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
    }
    if model.task.is_none() {
        model.task = model
            .architecture
            .as_deref()
            .and_then(task_from_architecture);
    }
    if model.size_label.is_none() {
        model.size_label = [
            Some(model.name.as_str()),
            model.repo.as_deref(),
            model.base_model.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find_map(size_label_in);
    }
    model
}

/// `…/models--Org--Name/snapshots/<hash>`, LM Studio's `models/Org/Name`.
fn repo_from_path(root: &Path) -> Option<String> {
    let text = root.to_string_lossy();
    if let Some(start) = text.find("/models--") {
        let rest = &text[start + "/models--".len()..];
        let repo = rest.split('/').next()?;
        let (org, name) = repo.split_once("--")?;
        return Some(format!("{org}/{name}"));
    }
    for marker in [
        "/.lmstudio/models/",
        "/.cache/lm-studio/models/",
        "/.omlx/models/",
    ] {
        if let Some(start) = text.find(marker) {
            let mut parts = text[start + marker.len()..].split('/');
            if let (Some(org), Some(name)) = (parts.next(), parts.next()) {
                if !name.is_empty() && !name.ends_with(".gguf") {
                    return Some(format!("{org}/{name}"));
                }
            }
        }
    }
    None
}

fn read_folder(root: &Path, model: &mut LoadedModel) {
    let config = read_json(&root.join("config.json"));
    let card = std::fs::read_to_string(root.join("README.md")).ok();

    // Weight files on disk.
    let mut weights: Vec<(PathBuf, u64)> = Vec::new();
    let mut component_dirs = vec![root.to_path_buf()];
    if root.join("model_index.json").is_file() {
        if let Ok(entries) = std::fs::read_dir(root) {
            component_dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    for dir in &component_dirs {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten().take(2000) {
                let p = e.path();
                if WEIGHT_EXTENSIONS.contains(&extension(&p).as_str()) && p.is_file() {
                    // Training state and optimizer files are not the model.
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with("optimizer") || name.starts_with("training_args") {
                        continue;
                    }
                    let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                    weights.push((p, size));
                }
            }
        }
    }
    model.files_total = weights.len();
    model.disk_size = weights.iter().map(|(_, s)| s).sum();
    let ext_count = |ext: &str| weights.iter().filter(|(p, _)| extension(p) == ext).count();
    model.format = if ext_count("gguf") > 0 {
        "GGUF".into()
    } else if ext_count("safetensors") > 0 {
        "safetensors".into()
    } else if ext_count("mlpackage") + ext_count("mlmodel") > 0 {
        "Core ML".into()
    } else if ext_count("onnx") > 0 {
        "ONNX".into()
    } else if ext_count("npz") > 0 {
        "MLX (npz)".into()
    } else if ext_count("pt") + ext_count("pth") + ext_count("bin") + ext_count("ckpt") > 0 {
        "PyTorch".into()
    } else {
        crate::tr!("веса модели")
    };
    if root.join("model_index.json").is_file() {
        model.format = format!("{} (Diffusers)", model.format);
    }

    if let Some(card) = card.as_deref() {
        read_card(card, model);
    }
    if let Some(config) = config.as_ref() {
        read_config(config, model);
    } else if let Some(index) = read_json(&root.join("model_index.json")) {
        model.architecture = index
            .get("_class_name")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    // A single GGUF inside a folder: its header knows more than the folder.
    if model.format == "GGUF" && model.architecture.is_none() {
        if let Some((path, _)) = weights.iter().find(|(p, _)| extension(p) == "gguf") {
            if let Some(header) = read_gguf(path) {
                apply_gguf(&header, model, path);
            }
        }
    }
    if config
        .as_ref()
        .is_some_and(|c| c.get("quantization").is_some())
        || card
            .as_deref()
            .is_some_and(|c| c.contains("library_name: mlx"))
    {
        model.format = "MLX".into();
    }

    // Parameters from the weights' size when the authors did not say.
    let total = read_json(&root.join("model.safetensors.index.json"))
        .and_then(|i| i.pointer("/metadata/total_size").and_then(Value::as_u64))
        .unwrap_or(model.disk_size);
    if model.parameters.is_none() && total > 0 {
        let bits = model_bits(config.as_ref());
        model.parameters = bits.map(|b| (total as f64 * 8.0 / b) as u64);
    }
}

fn read_single_file(path: &Path, model: &mut LoadedModel) {
    model.files_total = 1;
    model.disk_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    // Split GGUF: count the parts next to it.
    if let Some(stem) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".gguf"))
    {
        if let Some(dir) = path.parent() {
            let parts: Vec<(PathBuf, u64)> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    (split_stem(&name) == Some(stem))
                        .then(|| (e.path(), e.metadata().map(|m| m.len()).unwrap_or(0)))
                })
                .collect();
            if !parts.is_empty() {
                model.files_total = parts.len();
                model.disk_size = parts.iter().map(|(_, s)| s).sum();
                if let Some((first, _)) = parts.iter().min_by_key(|(p, _)| p.clone()) {
                    model.format = "GGUF".into();
                    if let Some(header) = read_gguf(first) {
                        apply_gguf(&header, model, first);
                    }
                    return;
                }
            }
        }
    }
    model.format = if is_ollama_blob(path) {
        "GGUF (Ollama)".into()
    } else {
        extension(path).to_uppercase()
    };
    if let Some(header) = read_gguf(path) {
        if model.format != "GGUF (Ollama)" {
            model.format = "GGUF".into();
        }
        apply_gguf(&header, model, path);
    }
    if is_ollama_blob(path) {
        if let Some(name) = ollama_name(path) {
            model.repo = Some(name.clone());
            if model.name.is_empty() {
                model.name = name;
            }
        }
    }
    if model.precision.is_none() {
        model.precision = quant_in_name(&path.to_string_lossy());
        model.quantized = model.precision.is_some();
    }
}

/// The YAML header of the model card and its first paragraph.
fn read_card(card: &str, model: &mut LoadedModel) {
    let mut body = card;
    if let Some(rest) = card.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let header = &rest[..end];
            body = &rest[end + 4..];
            let mut key = "";
            for line in header.lines() {
                if let Some(item) = line.trim_start().strip_prefix("- ") {
                    if key == "base_model" && model.base_model.is_none() {
                        model.base_model = Some(item.trim().trim_matches('"').to_string());
                    }
                    continue;
                }
                let Some((k, v)) = line.split_once(':') else {
                    continue;
                };
                if line.starts_with(' ') {
                    continue;
                }
                key = k.trim();
                let v = v.trim().trim_matches('"');
                if v.is_empty() {
                    continue;
                }
                match key {
                    "base_model" => model.base_model = Some(v.to_string()),
                    "license" => model.license = Some(v.to_string()),
                    "pipeline_tag" => model.task = Some(task_name(v)),
                    _ => {}
                }
            }
        }
    }
    // The intro (before the first "## ") holds notes, tables and the
    // description: pick the paragraph that reads like "X is a … model".
    let mut title = None;
    let mut paragraphs: Vec<String> = Vec::new();
    let mut current = String::new();
    for line in body.lines() {
        let line = line.trim();
        if title.is_none() {
            if let Some(t) = line.strip_prefix("# ") {
                title = Some(t.trim().to_string());
            }
            continue;
        }
        if line.starts_with("## ") {
            break;
        }
        let prose =
            !line.is_empty() && !line.starts_with(['#', '-', '*', '!', '[', '<', '|', '>', '`']);
        if prose {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(line);
        } else if !current.is_empty() {
            paragraphs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    let score = |p: &str| {
        let lower = p.to_lowercase();
        let mut score = 0;
        // Russian model cards say «модель». i18n-ignore below.
        let mentions_model = lower.contains("model") || lower.contains("модел"); // i18n-ignore
        if mentions_model {
            score += 1;
        }
        if lower.contains(" is a ")
            || lower.contains(" is an ")
            || p.starts_with("A ")
            || p.starts_with("An ")
        {
            score += 3;
        }
        if lower.contains("quantiz") {
            score -= 1;
        }
        score
    };
    let best = paragraphs
        .iter()
        .take(10)
        .enumerate()
        .max_by_key(|(i, p)| (score(p), std::cmp::Reverse(*i)))
        .map(|(_, p)| p.clone());
    if let Some(title) = title.filter(|t| t.len() <= 80 && !t.contains('[')) {
        model.name = title;
    }
    if let Some(paragraph) = best {
        model.description = Some(first_sentences(&strip_markdown(&paragraph), 320));
    }
}

fn strip_markdown(text: &str) -> String {
    // [label](link) -> label; drop emphasis marks.
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find("](")
            .and_then(|mid| after[mid..].find(')').map(|close| (mid, mid + close)))
        {
            Some((mid, close)) => {
                out.push_str(&after[..mid]);
                rest = &after[close + 1..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

fn first_sentences(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().take(limit).collect();
    match cut.rfind(". ") {
        Some(end) if end > limit / 3 => cut[..=end].to_string(),
        _ => format!("{}…", cut.trim_end()),
    }
}

fn task_name(tag: &str) -> String {
    match tag {
        "text-generation" => crate::tr!("генерация текста"),
        "image-text-to-text" => crate::tr!("понимает текст и картинки, отвечает текстом"),
        "any-to-any" => crate::tr!("мультимодальная: текст, картинки, звук"),
        "automatic-speech-recognition" => crate::tr!("распознавание речи"),
        "text-to-speech" | "text-to-audio" => crate::tr!("синтез речи и звука"),
        "text-to-image" => crate::tr!("генерация картинок"),
        "image-to-image" => crate::tr!("обработка картинок"),
        "text-to-video" | "image-to-video" => crate::tr!("генерация видео"),
        "feature-extraction" | "sentence-similarity" => crate::tr!("эмбеддинги: поиск по смыслу"),
        "text-classification" | "zero-shot-classification" => crate::tr!("классификация текста"),
        "image-classification" => crate::tr!("распознавание картинок"),
        "translation" => crate::tr!("перевод"),
        "summarization" => crate::tr!("пересказ текста"),
        other => other.replace('-', " "),
    }
}

fn task_from_architecture(arch: &str) -> Option<String> {
    let lower = arch.to_lowercase();
    let task = if lower.contains("asr")
        || lower.contains("whisper")
        || lower.contains("speechrecognition")
        || lower.contains("ctc")
    {
        crate::tr!("распознавание речи")
    } else if lower.contains("tts") || lower.contains("texttospeech") || lower.contains("kokoro") {
        crate::tr!("синтез речи")
    } else if lower.contains("unet")
        || lower.contains("diffusion")
        || lower.contains("transformer2d")
        || lower.contains("flux")
    {
        crate::tr!("генерация картинок")
    } else if lower.contains("embedding")
        || lower.ends_with("model") && (lower.contains("bert") || lower.contains("e5"))
    {
        crate::tr!("эмбеддинги: поиск по смыслу")
    } else if lower.contains("conditionalgeneration")
        && (lower.contains("vl") || lower.contains("omni") || lower.contains("vision"))
    {
        crate::tr!("понимает текст и картинки, отвечает текстом")
    } else if lower.contains("causallm")
        || lower.contains("conditionalgeneration")
        || ["llama", "qwen", "gemma", "mistral", "phi", "gpt"]
            .iter()
            .any(|f| lower.starts_with(f))
    {
        crate::tr!("генерация текста")
    } else {
        return None;
    };
    Some(task)
}

/// The language model's settings sit at the top or under a sub-config.
fn pick(config: &Value, key: &str) -> Option<Value> {
    const NESTED: &[&str] = &[
        "",
        "/text_config",
        "/thinker_config/text_config",
        "/llm_config",
        "/language_config",
        "/language_model",
    ];
    NESTED.iter().find_map(|prefix| {
        let node = if prefix.is_empty() {
            Some(config)
        } else {
            config.pointer(prefix)
        }?;
        node.get(key).filter(|v| !v.is_null()).cloned()
    })
}

fn read_config(config: &Value, model: &mut LoadedModel) {
    model.architecture = config
        .get("architectures")
        .and_then(|a| a.get(0))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            config
                .get("model_type")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let num = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| pick(config, k).and_then(|v| v.as_u64()))
    };
    model.layers = num(&["num_hidden_layers", "n_layer", "num_layers"]);
    model.context = num(&[
        "max_position_embeddings",
        "n_positions",
        "max_seq_len",
        "seq_length",
    ]);
    model.experts = num(&["num_experts", "num_local_experts", "n_routed_experts"]);
    model.experts_active = num(&["num_experts_per_tok", "num_experts_per_token", "moe_topk"]);

    let dtype = ["torch_dtype", "dtype"]
        .iter()
        .find_map(|k| config.get(*k).and_then(Value::as_str))
        .map(str::to_string);
    if let Some(q) = config
        .get("quantization")
        .or_else(|| config.get("quantization_config"))
    {
        model.quantized = true;
        let method = q.get("quant_method").and_then(Value::as_str);
        let bits = ["bits", "w_bit", "weight_bits", "num_bits"]
            .iter()
            .find_map(|k| q.get(*k).and_then(Value::as_u64))
            .or_else(|| {
                q.pointer("/config_groups/group_0/weights/num_bits")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                q.get("load_in_4bit")
                    .and_then(Value::as_bool)
                    .filter(|b| *b)
                    .map(|_| 4)
            })
            .or_else(|| {
                q.get("load_in_8bit")
                    .and_then(Value::as_bool)
                    .filter(|b| *b)
                    .map(|_| 8)
            });
        let group = q
            .get("group_size")
            .or_else(|| q.get("q_group_size"))
            .and_then(Value::as_u64);
        let label = match method {
            None if config.get("quantization").is_some() => "MLX".to_string(),
            None => crate::tr!("сжатая"),
            Some("fp8") => "FP8".into(),
            Some("mxfp4") => "MXFP4".into(),
            Some("bitsandbytes") => "bitsandbytes".into(),
            Some("compressed-tensors") => "compressed-tensors".into(),
            Some(m) => m.to_uppercase(),
        };
        model.precision = Some(match (bits, group) {
            (Some(b), Some(g)) => {
                crate::tr!("{b} бит ({label}, группа {g})", b = b, label = label, g = g)
            }
            (Some(b), None) => crate::tr!("{b} бит ({label})", b = b, label = label),
            (None, Some(g)) => crate::tr!("{label}, группа {g}", label = label, g = g),
            (None, None) => label,
        });
    } else if let Some(dtype) = dtype {
        let short = match dtype.as_str() {
            "bfloat16" => "BF16",
            "float16" => "FP16",
            "float32" => "FP32",
            other => other,
        };
        model.precision = Some(crate::tr!("{short}, без сжатия", short = short));
    }
}

/// Bits per parameter as stored, for estimating the parameter count.
fn model_bits(config: Option<&Value>) -> Option<f64> {
    let config = config?;
    if let Some(q) = config
        .get("quantization")
        .or_else(|| config.get("quantization_config"))
    {
        let bits = ["bits", "w_bit", "weight_bits", "num_bits"]
            .iter()
            .find_map(|k| q.get(*k).and_then(Value::as_u64))? as f64;
        let group = q
            .get("group_size")
            .and_then(Value::as_u64)
            .unwrap_or(64)
            .max(1) as f64;
        // Scale and bias per group, 16 bits each.
        return Some(bits + 32.0 / group);
    }
    let dtype = ["torch_dtype", "dtype"]
        .iter()
        .find_map(|k| config.get(*k).and_then(Value::as_str))?;
    match dtype {
        "bfloat16" | "float16" => Some(16.0),
        "float32" => Some(32.0),
        _ => None,
    }
}

/// "30B-A3B", "8B", "1.5B", "270M" in a name.
fn size_label_in(text: &str) -> Option<String> {
    let text = text.rsplit('/').next().unwrap_or(text);
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if boundary && bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'B' | b'b' | b'M' | b'm' | b'T' | b't') {
                let end = i + 1;
                if end == bytes.len() || !bytes[end].is_ascii_alphanumeric() {
                    let mut label = text[start..end].to_uppercase();
                    // Mixture of experts: "-A3B" active parameters.
                    let rest = &text[end..];
                    let active = ["-A", "-a", " A", "_A", "-a"]
                        .iter()
                        .find_map(|p| rest.strip_prefix(p));
                    if let Some(active) = active {
                        let n: String = active
                            .chars()
                            .take_while(|c| c.is_ascii_digit() || *c == '.')
                            .collect();
                        if !n.is_empty() && active[n.len()..].starts_with(['B', 'b']) {
                            label.push_str(&format!("-A{n}B"));
                        }
                    }
                    return Some(label);
                }
            }
        }
        i += 1;
    }
    None
}

/// "Q4_K_M", "Q8_0", "IQ3_XS", "4bit", "oQ6e" in a file or folder name.
fn quant_in_name(text: &str) -> Option<String> {
    let upper = text.rsplit('/').next().unwrap_or(text).to_uppercase();
    for part in upper.split(|c: char| c == '-' || c == '.' || c == '/') {
        let part = part.trim_start_matches("AD_");
        // "Q6_K", "IQ3_XS", "Q8_0": the letter is followed by the bit count.
        let is_q = part
            .strip_prefix("IQ")
            .or_else(|| part.strip_prefix('Q'))
            .is_some_and(|rest| {
                rest.starts_with(|c: char| c.is_ascii_digit())
                    && (rest.len() == 1 || rest[1..].starts_with('_'))
            })
            && part.len() <= 8;
        if is_q || matches!(part, "F16" | "BF16" | "F32" | "FP16" | "FP8" | "MXFP4") {
            return Some(part.to_string());
        }
        if let Some(bits) = part.strip_suffix("BIT") {
            if bits.chars().all(|c| c.is_ascii_digit()) && !bits.is_empty() {
                return Some(crate::tr!("{bits} бит", bits = bits));
            }
        }
    }
    None
}

fn read_json(path: &Path) -> Option<Value> {
    let meta = std::fs::metadata(path).ok()?;
    // The shard index lists every tensor: a few MB is fine, more is not a config.
    if meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Ollama keeps weights as content-addressed blobs; a manifest names them.
fn ollama_name(blob: &Path) -> Option<String> {
    let digest = blob.file_name()?.to_str()?.replace("sha256-", "sha256:");
    let manifests = blob.parent()?.parent()?.join("manifests");
    let mut stack = vec![(manifests.clone(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 4 {
                    stack.push((p, depth + 1));
                }
            } else if std::fs::read_to_string(&p).is_ok_and(|t| t.contains(&digest)) {
                let rel = p.strip_prefix(&manifests).ok()?;
                let parts: Vec<String> = rel
                    .iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect();
                // registry/namespace/model/tag
                if parts.len() >= 3 {
                    let n = parts.len();
                    let ns = &parts[n - 3];
                    let model = &parts[n - 2];
                    let tag = &parts[n - 1];
                    return Some(if ns == "library" {
                        format!("{model}:{tag}")
                    } else {
                        format!("{ns}/{model}:{tag}")
                    });
                }
            }
        }
    }
    None
}

// GGUF header: magic, version, tensor count, then typed key/value pairs.

#[derive(Debug, Clone, PartialEq)]
enum GgufValue {
    Int(i128),
    Float(f64),
    Bool(bool),
    Text(String),
    Other,
}

fn read_gguf(path: &Path) -> Option<HashMap<String, GgufValue>> {
    let file = File::open(path).ok()?;
    let mut r = BufReader::with_capacity(1 << 16, file);
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).ok()?;
    if &magic != b"GGUF" {
        return None;
    }
    let version = read_u32(&mut r)?;
    if version < 2 {
        return None;
    }
    let _tensors = read_u64(&mut r)?;
    let count = read_u64(&mut r)?.min(10_000);
    let mut out = HashMap::new();
    for _ in 0..count {
        let key = read_string(&mut r, 1024)?;
        let kind = read_u32(&mut r)?;
        // Tokenizer vocabularies come last and are huge: nothing after them matters.
        if key.starts_with("tokenizer.") {
            break;
        }
        let value = read_value(&mut r, kind)?;
        out.insert(key, value);
    }
    Some(out)
}

fn read_value<R: Read + Seek>(r: &mut R, kind: u32) -> Option<GgufValue> {
    Some(match kind {
        0 => GgufValue::Int(read_n::<1, _>(r)?[0] as i128),
        1 => GgufValue::Int(read_n::<1, _>(r)?[0] as i8 as i128),
        2 => GgufValue::Int(u16::from_le_bytes(read_n(r)?) as i128),
        3 => GgufValue::Int(i16::from_le_bytes(read_n(r)?) as i128),
        4 => GgufValue::Int(read_u32(r)? as i128),
        5 => GgufValue::Int(i32::from_le_bytes(read_n(r)?) as i128),
        6 => GgufValue::Float(f32::from_le_bytes(read_n(r)?) as f64),
        7 => GgufValue::Bool(read_n::<1, _>(r)?[0] != 0),
        8 => GgufValue::Text(read_string(r, 1 << 20)?),
        9 => {
            let item = read_u32(r)?;
            let len = read_u64(r)?;
            for _ in 0..len.min(10_000_000) {
                if item == 8 {
                    let n = read_u64(r)?;
                    r.seek(SeekFrom::Current(i64::try_from(n).ok()?)).ok()?;
                } else {
                    let size = match item {
                        0 | 1 | 7 => 1,
                        2 | 3 => 2,
                        4 | 5 | 6 => 4,
                        10..=12 => 8,
                        _ => return None,
                    };
                    r.seek(SeekFrom::Current((size * len) as i64)).ok()?;
                    break;
                }
            }
            GgufValue::Other
        }
        10 => GgufValue::Int(read_u64(r)? as i128),
        11 => GgufValue::Int(i64::from_le_bytes(read_n(r)?) as i128),
        12 => GgufValue::Float(f64::from_le_bytes(read_n(r)?)),
        _ => return None,
    })
}

fn read_n<const N: usize, R: Read>(r: &mut R) -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    r.read_exact(&mut buf).ok()?;
    Some(buf)
}
fn read_u32<R: Read>(r: &mut R) -> Option<u32> {
    Some(u32::from_le_bytes(read_n(r)?))
}
fn read_u64<R: Read>(r: &mut R) -> Option<u64> {
    Some(u64::from_le_bytes(read_n(r)?))
}
fn read_string<R: Read>(r: &mut R, limit: u64) -> Option<String> {
    let len = read_u64(r)?;
    if len > limit {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn apply_gguf(h: &HashMap<String, GgufValue>, model: &mut LoadedModel, path: &Path) {
    let text = |k: &str| match h.get(k) {
        Some(GgufValue::Text(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        _ => None,
    };
    let int = |k: &str| match h.get(k) {
        Some(GgufValue::Int(v)) if *v >= 0 => Some(*v as u64),
        _ => None,
    };
    let arch = text("general.architecture");
    if let Some(name) = text("general.name") {
        model.name = name;
    }
    model.architecture = arch.clone().or(model.architecture.take());
    model.size_label = text("general.size_label").or(model.size_label.take());
    model.license = text("general.license").or(model.license.take());
    if model.base_model.is_none() {
        model.base_model = match (
            text("general.base_model.0.organization"),
            text("general.base_model.0.name"),
        ) {
            (Some(org), Some(name)) => Some(format!("{org}/{name}")),
            (None, Some(name)) => Some(name),
            _ => None,
        };
    }
    if let Some(description) = text("general.description") {
        model.description = Some(first_sentences(&description, 320));
    }
    if let Some(arch) = arch.as_deref() {
        model.context = int(&format!("{arch}.context_length")).or(model.context);
        model.layers = int(&format!("{arch}.block_count")).or(model.layers);
        model.experts = int(&format!("{arch}.expert_count"))
            .filter(|n| *n > 0)
            .or(model.experts);
        model.experts_active = int(&format!("{arch}.expert_used_count"))
            .filter(|n| *n > 0)
            .or(model.experts_active);
    }
    let file_type = int("general.file_type").and_then(|t| gguf_file_type(t).map(str::to_string));
    model.precision = quant_in_name(&path.to_string_lossy())
        .filter(|q| q.contains('_') || q.starts_with("IQ"))
        .or(file_type)
        .or(model.precision.take());
    model.quantized = model
        .precision
        .as_deref()
        .is_some_and(|p| !matches!(p, "F32" | "F16" | "BF16"));
}

fn gguf_file_type(t: u64) -> Option<&'static str> {
    Some(match t {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tm-model-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_a_sharded_safetensors_folder() {
        let dir = scratch("st");
        std::fs::write(
            dir.join("config.json"),
            r#"{"architectures":["Qwen3OmniMoeForConditionalGeneration"],"model_type":"qwen3_omni_moe","dtype":"bfloat16",
               "thinker_config":{"text_config":{"num_hidden_layers":48,"max_position_embeddings":65536,"num_experts":128,"num_experts_per_tok":8}}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("README.md"),
            "---\nlicense: apache-2.0\npipeline_tag: image-text-to-text\nbase_model: Qwen/Qwen3-Omni-30B-A3B-Instruct\ntags:\n- x\n---\n\n# Example-Omni\n\n- **Announcement:** x\n\nExample-Omni is a 30B-A3B [mixture-of-experts](http://x) model. It reads text.\n\n## Model\n",
        )
        .unwrap();
        for i in 1..=3 {
            std::fs::write(
                dir.join(format!("model-0000{i}-of-00003.safetensors")),
                vec![0u8; 100],
            )
            .unwrap();
        }
        let open = vec![dir
            .join("model-00001-of-00003.safetensors")
            .to_string_lossy()
            .into_owned()];
        let hints = Hints {
            pid: 1,
            start: 1,
            command: "python serve.py",
            environ: &[],
            cwd: None,
        };
        let cache = ModelCache::default();
        let models = describe(&open, &hints, &cache);
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.name, "Example-Omni");
        assert_eq!(
            m.base_model.as_deref(),
            Some("Qwen/Qwen3-Omni-30B-A3B-Instruct")
        );
        assert_eq!(m.size_label.as_deref(), Some("30B-A3B"));
        assert_eq!(
            m.task.as_deref(),
            Some("понимает текст и картинки, отвечает текстом")
        );
        assert_eq!(m.precision.as_deref(), Some("BF16, без сжатия"));
        assert!(!m.quantized);
        assert_eq!(m.layers, Some(48));
        assert_eq!(m.context, Some(65536));
        assert_eq!((m.experts, m.experts_active), (Some(128), Some(8)));
        assert_eq!((m.files_open, m.files_total), (1, 3));
        assert_eq!(m.format, "safetensors");
        assert_eq!(
            m.description.as_deref(),
            Some("Example-Omni is a 30B-A3B mixture-of-experts model. It reads text.")
        );
        assert_eq!(m.source, "open");
        // Weights read and closed: the process still has the model.
        let later = describe(&[], &hints, &cache);
        assert_eq!(
            (later.len(), later[0].source.as_str(), later[0].files_open),
            (1, "earlier", 0)
        );

        // A service that names the folder in an imported module of its project.
        let project = scratch("code");
        std::fs::create_dir_all(project.join("service")).unwrap();
        std::fs::create_dir_all(project.join("filter")).unwrap();
        std::fs::write(project.join("pyproject.toml"), "").unwrap();
        std::fs::write(
            project.join("service/main.py"),
            "import os\nfrom text_filter import TextFilter\n",
        )
        .unwrap();
        std::fs::write(
            project.join("filter/text_filter.py"),
            format!(
                "MODEL_DIR = Path(os.environ.get(\n    \"MODEL_DIR_OVERRIDE\", \"{}\"))\n",
                dir.display()
            ),
        )
        .unwrap();
        let script = project.join("service/main.py");
        let command = format!("/usr/bin/python {}", script.display());
        let hints = Hints {
            pid: 2,
            start: 2,
            command: &command,
            environ: &[],
            cwd: Some("/"),
        };
        let models = describe(&[], &hints, &cache);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].source, "code");
        assert_eq!(models[0].source_detail.as_deref(), Some("text_filter.py"));
        let env = vec![format!("MODEL_DIR_OVERRIDE={}", dir.display())];
        let hints = Hints {
            pid: 3,
            start: 3,
            command: "python -m x",
            environ: &env,
            cwd: None,
        };
        let models = describe(&[], &hints, &cache);
        assert_eq!(
            (
                models[0].source.as_str(),
                models[0].source_detail.as_deref()
            ),
            ("env", Some("MODEL_DIR_OVERRIDE"))
        );
        std::fs::remove_dir_all(project).ok();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reads_mlx_quantization_and_hf_cache_names() {
        let dir = scratch("mlx").join("models--mlx-community--Qwen3-8B-4bit/snapshots/abc");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            r#"{"model_type":"qwen3","num_hidden_layers":36,"quantization":{"group_size":64,"bits":4}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("model.safetensors"), vec![0u8; 10]).unwrap();
        let m = read_model(&dir);
        assert_eq!(m.repo.as_deref(), Some("mlx-community/Qwen3-8B-4bit"));
        assert_eq!(m.name, "Qwen3-8B-4bit");
        assert_eq!(m.format, "MLX");
        assert_eq!(m.precision.as_deref(), Some("4 бит (MLX, группа 64)"));
        assert!(m.quantized);
        assert_eq!(m.size_label.as_deref(), Some("8B"));
        std::fs::remove_dir_all(dir.ancestors().nth(3).unwrap()).ok();
    }

    #[test]
    fn reads_a_gguf_header() {
        let dir = scratch("gguf");
        let path = dir.join("Example-35B-A3B-Instruct-Q6_K.gguf");
        let mut f = File::create(&path).unwrap();
        let s = |f: &mut File, t: &str| {
            f.write_all(&(t.len() as u64).to_le_bytes()).unwrap();
            f.write_all(t.as_bytes()).unwrap();
        };
        f.write_all(b"GGUF").unwrap();
        f.write_all(&3u32.to_le_bytes()).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        f.write_all(&6u64.to_le_bytes()).unwrap();
        s(&mut f, "general.architecture");
        f.write_all(&8u32.to_le_bytes()).unwrap();
        s(&mut f, "qwen3moe");
        s(&mut f, "general.name");
        f.write_all(&8u32.to_le_bytes()).unwrap();
        s(&mut f, "Example 35B A3B Instruct");
        s(&mut f, "general.tags");
        f.write_all(&9u32.to_le_bytes()).unwrap();
        f.write_all(&8u32.to_le_bytes()).unwrap();
        f.write_all(&2u64.to_le_bytes()).unwrap();
        s(&mut f, "a");
        s(&mut f, "bb");
        s(&mut f, "qwen3moe.context_length");
        f.write_all(&4u32.to_le_bytes()).unwrap();
        f.write_all(&262144u32.to_le_bytes()).unwrap();
        s(&mut f, "general.file_type");
        f.write_all(&4u32.to_le_bytes()).unwrap();
        f.write_all(&18u32.to_le_bytes()).unwrap();
        s(&mut f, "tokenizer.ggml.model");
        f.write_all(&8u32.to_le_bytes()).unwrap();
        s(&mut f, "gpt2");
        drop(f);
        let hints = Hints {
            pid: 1,
            start: 1,
            command: "llama-server",
            environ: &[],
            cwd: None,
        };
        let models = describe(
            &[path.to_string_lossy().into_owned()],
            &hints,
            &ModelCache::default(),
        );
        let m = &models[0];
        assert_eq!(m.name, "Example 35B A3B Instruct");
        assert_eq!(m.architecture.as_deref(), Some("qwen3moe"));
        assert_eq!(m.context, Some(262144));
        assert_eq!(m.precision.as_deref(), Some("Q6_K"));
        assert!(m.quantized);
        assert_eq!(m.format, "GGUF");
        assert_eq!(m.size_label.as_deref(), Some("35B-A3B"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn names_sizes_and_quantization() {
        assert_eq!(
            size_label_in("Qwen/Qwen3-Omni-30B-A3B-Instruct").as_deref(),
            Some("30B-A3B")
        );
        assert_eq!(size_label_in("gemma-3-270m-it").as_deref(), Some("270M"));
        assert_eq!(size_label_in("Llama-3.1-8B").as_deref(), Some("8B"));
        assert_eq!(size_label_in("Qwen3-8B-4bit").as_deref(), Some("8B"));
        assert_eq!(size_label_in("example-omni"), None);
        assert_eq!(
            quant_in_name("x/Model-Q4_K_M.gguf").as_deref(),
            Some("Q4_K_M")
        );
        assert_eq!(quant_in_name("Qwen3-8B-4bit").as_deref(), Some("4 бит"));
        assert_eq!(split_stem("m-00002-of-00003.gguf"), Some("m"));
        assert_eq!(split_stem("m.gguf"), None);
        assert_eq!(
            repo_from_path(Path::new(
                "/Users/a/.lmstudio/models/lmstudio-community/Qwen3-8B-GGUF"
            ))
            .as_deref(),
            Some("lmstudio-community/Qwen3-8B-GGUF")
        );
    }

    /// `MODEL=/path/to/model cargo test live_model -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_model() {
        let path = std::env::var("MODEL").expect("MODEL");
        println!("{:#?}", read_model(Path::new(&path)));
    }
}
