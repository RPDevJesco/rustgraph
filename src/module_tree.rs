use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Visibility of a module or item
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Visibility {
    Public,
    Private,
    Crate,       // pub(crate)
    Super,       // pub(super)
    Restricted,  // pub(in path)
}

impl Default for Visibility {
    fn default() -> Self {
        Visibility::Private
    }
}

/// An item defined in a module (function, struct, etc.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    pub visibility: Visibility,
    pub span: (usize, usize), // (start_byte, end_byte)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    Function,
    Struct,
    Enum,
    Trait,
    Const,
    Static,
    TypeAlias,
    Macro,
    Impl,
}

/// A module in the project
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Module {
    /// Module name (e.g., "utils", "parser")
    pub name: String,

    /// Module path like ["crate", "utils", "parser"]
    pub path: Vec<String>,

    /// File path on disk
    pub file_path: PathBuf,

    /// Items defined in this module
    pub items: Vec<Item>,

    /// Child modules (both file-based and inline)
    pub children: Vec<Module>,

    /// Whether this module is inline (mod foo { ... })
    pub is_inline: bool,

    /// Visibility of this module
    pub visibility: Visibility,

    /// Re-exports (pub use ...)
    pub reexports: Vec<ReExport>,
}

/// A re-export declaration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReExport {
    /// What it's called in this module (might be renamed with `as`)
    pub local_name: Option<String>,

    /// The full path being re-exported
    pub target_path: Vec<String>,

    /// Whether it's a glob re-export (pub use foo::*)
    pub is_glob: bool,
}

/// The complete module tree for a project
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleTree {
    /// Root module (lib.rs or main.rs)
    pub root: Module,

    /// Quick lookup: module path -> file path
    pub path_to_file: HashMap<Vec<String>, PathBuf>,

    /// Quick lookup: file path -> module path
    pub file_to_path: HashMap<PathBuf, Vec<String>>,

    /// The crate name
    pub crate_name: String,

    /// Source root directory
    pub src_root: PathBuf,
}

impl ModuleTree {
    /// Get a module by its path
    pub fn get_module(&self, path: &[String]) -> Option<&Module> {
        fn find_in<'a>(module: &'a Module, target: &[String], depth: usize) -> Option<&'a Module> {
            if depth >= target.len() {
                return Some(module);
            }
            if depth < module.path.len() && module.path[depth] != target[depth] {
                return None;
            }
            if module.path == target {
                return Some(module);
            }
            for child in &module.children {
                if let Some(found) = find_in(child, target, depth + 1) {
                    return Some(found);
                }
            }
            None
        }
        find_in(&self.root, path, 0)
    }
}

/// Build the module tree from a src directory
pub fn build_module_tree(src_path: &Path) -> Result<ModuleTree, Box<dyn std::error::Error>> {
    let src_path = src_path.canonicalize()?;
    
    // Determine crate name from parent directory or Cargo.toml
    let crate_name = src_path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "crate".to_string());

    // Find the root file (lib.rs or main.rs)
    let root_file = if src_path.join("lib.rs").exists() {
        src_path.join("lib.rs")
    } else if src_path.join("main.rs").exists() {
        src_path.join("main.rs")
    } else {
        return Err("No lib.rs or main.rs found in src directory".into());
    };

    let mut path_to_file = HashMap::new();
    let mut file_to_path = HashMap::new();

    // Build the root module
    let root = build_module_recursive(
        &src_path,
        &root_file,
        vec!["crate".to_string()],
        &mut path_to_file,
        &mut file_to_path,
    )?;

    Ok(ModuleTree {
        root,
        path_to_file,
        file_to_path,
        crate_name,
        src_root: src_path,
    })
}

fn build_module_recursive(
    src_root: &Path,
    file_path: &Path,
    module_path: Vec<String>,
    path_to_file: &mut HashMap<Vec<String>, PathBuf>,
    file_to_path: &mut HashMap<PathBuf, Vec<String>>,
) -> Result<Module, Box<dyn std::error::Error>> {
    let canonical = file_path.canonicalize().unwrap_or_else(|_| file_path.to_path_buf());
    
    path_to_file.insert(module_path.clone(), canonical.clone());
    file_to_path.insert(canonical.clone(), module_path.clone());

    let name = if module_path.len() == 1 {
        "crate".to_string()
    } else {
        module_path.last().cloned().unwrap_or_default()
    };

    // Find child modules - look for:
    // 1. mod.rs pattern: foo/mod.rs with siblings foo/bar.rs
    // 2. Modern pattern: foo.rs with foo/bar.rs
    let mut children = Vec::new();

    // Determine the directory to look for submodules
    let submodule_dir = if file_path.file_name().map(|f| f == "mod.rs").unwrap_or(false) {
        // mod.rs pattern: look in same directory
        file_path.parent().map(|p| p.to_path_buf())
    } else if file_path.file_name().map(|f| f == "lib.rs" || f == "main.rs").unwrap_or(false) {
        // Root file: look in src directory
        Some(src_root.to_path_buf())
    } else {
        // Modern pattern: foo.rs -> look in foo/
        let stem = file_path.file_stem().map(|s| s.to_string_lossy());
        let parent = file_path.parent();
        match (stem, parent) {
            (Some(s), Some(p)) => {
                let sibling_dir = p.join(s.as_ref());
                if sibling_dir.exists() {
                    Some(sibling_dir)
                } else {
                    None
                }
            }
            _ => None,
        }
    };

    if let Some(dir) = submodule_dir {
        if dir.exists() {
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                
                // Skip the current file (canonicalize for reliable comparison)
                if let Ok(entry_canonical) = path.canonicalize() {
                    if entry_canonical == canonical {
                        continue;
                    }
                }

                // Skip non-rust files
                if path.extension().map(|e| e != "rs").unwrap_or(true) {
                    continue;
                }

                // Skip mod.rs (handled by parent)
                if path.file_name().map(|f| f == "mod.rs").unwrap_or(false) {
                    continue;
                }

                // Always skip lib.rs/main.rs - they're roots, not children
                if path.file_name().map(|f| f == "lib.rs" || f == "main.rs").unwrap_or(false) {
                    continue;
                }

                let child_name = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();

                let mut child_path = module_path.clone();
                child_path.push(child_name.clone());

                // Check if there's a directory with mod.rs instead
                let dir_with_mod = dir.join(&child_name).join("mod.rs");
                let actual_path = if dir_with_mod.exists() {
                    dir_with_mod
                } else {
                    path.clone()
                };

                let child = build_module_recursive(
                    src_root,
                    &actual_path,
                    child_path,
                    path_to_file,
                    file_to_path,
                )?;
                children.push(child);
            }

            // Also check for directories with mod.rs
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                
                if !path.is_dir() {
                    continue;
                }

                let dir_name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();

                // Skip if we already have this as a .rs file
                if children.iter().any(|c| c.name == dir_name) {
                    continue;
                }

                let mod_rs = path.join("mod.rs");
                if mod_rs.exists() {
                    let mut child_path = module_path.clone();
                    child_path.push(dir_name);

                    let child = build_module_recursive(
                        src_root,
                        &mod_rs,
                        child_path,
                        path_to_file,
                        file_to_path,
                    )?;
                    children.push(child);
                }
            }
        }
    }

    Ok(Module {
        name,
        path: module_path,
        file_path: canonical,
        items: Vec::new(),       // Filled in by parser
        children,
        is_inline: false,
        visibility: Visibility::Public,
        reexports: Vec::new(),   // Filled in by parser
    })
}

/// Get all modules as a flat list
pub fn flatten_modules(tree: &ModuleTree) -> Vec<&Module> {
    fn collect<'a>(module: &'a Module, result: &mut Vec<&'a Module>) {
        result.push(module);
        for child in &module.children {
            collect(child, result);
        }
    }
    let mut result = Vec::new();
    collect(&tree.root, &mut result);
    result
}
