use crate::module_tree::ModuleTree;
use crate::parser::ModuleDependencies;
use std::collections::HashMap;

/// A resolved dependency (source -> target)
#[derive(Debug, Clone)]
pub struct ResolvedDependency {
    /// Source module path
    pub from_module: Vec<String>,
    
    /// Target module path
    pub to_module: Vec<String>,
    
    /// Specific item if item-level
    pub item: Option<String>,
    
    /// Kind of dependency
    pub kind: DependencyKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencyKind {
    ModuleImport,    // use foo::bar (module-level)
    ItemImport,      // use foo::bar::baz (item-level)
    QualifiedPath,   // foo::bar::baz() in code
    ReExport,        // pub use foo::bar
}

/// All resolved dependencies for the project
#[derive(Debug)]
pub struct ResolvedProject {
    pub module_tree: ModuleTree,
    pub dependencies: Vec<ResolvedDependency>,
    pub module_deps: HashMap<Vec<String>, ModuleDependencies>,
}

/// Resolve all dependencies, following re-exports and aliases
pub fn resolve_dependencies(
    tree: &ModuleTree,
    deps: &HashMap<Vec<String>, ModuleDependencies>,
) -> Result<ResolvedProject, Box<dyn std::error::Error>> {
    let mut resolved = Vec::new();
    
    // Build a map of re-exports for quick lookup
    let reexport_map = build_reexport_map(deps);
    
    for (module_path, module_deps) in deps {
        // Resolve use statements
        for use_stmt in &module_deps.uses {
            if use_stmt.is_glob {
                // Glob imports create module-level dependency
                let target = resolve_path(&use_stmt.path, module_path, tree);
                if !target.is_empty() && is_internal_path(&target) {
                    resolved.push(ResolvedDependency {
                        from_module: module_path.clone(),
                        to_module: target,
                        item: None,
                        kind: if use_stmt.is_pub {
                            DependencyKind::ReExport
                        } else {
                            DependencyKind::ModuleImport
                        },
                    });
                }
            } else {
                for import in &use_stmt.imports {
                    let mut full_path = use_stmt.path.clone();
                    full_path.push(import.name.clone());
                    
                    // Resolve the path (handle crate::, super::, self::)
                    let resolved_path = resolve_path(&full_path, module_path, tree);
                    
                    // Skip external dependencies
                    if resolved_path.is_empty() || !is_internal_path(&resolved_path) {
                        continue;
                    }
                    
                    // Follow re-exports if any
                    let final_path = follow_reexports(&resolved_path, &reexport_map);
                    
                    // Determine if this is module-level or item-level
                    let (target_module, item) = split_module_and_item(&final_path, tree);
                    
                    resolved.push(ResolvedDependency {
                        from_module: module_path.clone(),
                        to_module: target_module,
                        item,
                        kind: if use_stmt.is_pub {
                            DependencyKind::ReExport
                        } else if resolved.last().map(|d| d.item.is_some()).unwrap_or(false) {
                            DependencyKind::ItemImport
                        } else {
                            DependencyKind::ModuleImport
                        },
                    });
                }
            }
        }
        
        // Resolve qualified paths in code
        for qp in &module_deps.qualified_paths {
            let resolved_path = resolve_path(&qp.path, module_path, tree);
            
            if resolved_path.is_empty() || !is_internal_path(&resolved_path) {
                continue;
            }
            
            let final_path = follow_reexports(&resolved_path, &reexport_map);
            let (target_module, item) = split_module_and_item(&final_path, tree);
            
            resolved.push(ResolvedDependency {
                from_module: module_path.clone(),
                to_module: target_module,
                item,
                kind: DependencyKind::QualifiedPath,
            });
        }
    }
    
    // Deduplicate
    resolved.sort_by(|a, b| {
        (&a.from_module, &a.to_module, &a.item).cmp(&(&b.from_module, &b.to_module, &b.item))
    });
    resolved.dedup_by(|a, b| {
        a.from_module == b.from_module && a.to_module == b.to_module && a.item == b.item
    });
    
    Ok(ResolvedProject {
        module_tree: tree.clone(),
        dependencies: resolved,
        module_deps: deps.clone(),
    })
}

fn build_reexport_map(deps: &HashMap<Vec<String>, ModuleDependencies>) -> HashMap<Vec<String>, Vec<String>> {
    let mut map = HashMap::new();
    
    for (module_path, module_deps) in deps {
        for reexport in &module_deps.reexports {
            if reexport.is_glob {
                continue; // Can't easily resolve globs
            }
            
            if let Some(local_name) = &reexport.local_name {
                let mut alias_path = module_path.clone();
                alias_path.push(local_name.clone());
                map.insert(alias_path, reexport.target_path.clone());
            }
        }
    }
    
    map
}

fn follow_reexports(path: &[String], reexport_map: &HashMap<Vec<String>, Vec<String>>) -> Vec<String> {
    let mut current = path.to_vec();
    let mut visited = std::collections::HashSet::new();
    
    // Follow re-export chain (with cycle detection)
    while let Some(target) = reexport_map.get(&current) {
        if !visited.insert(current.clone()) {
            break; // Cycle detected
        }
        current = target.clone();
    }
    
    current
}

/// Resolve a path relative to the current module
fn resolve_path(path: &[String], current_module: &[String], tree: &ModuleTree) -> Vec<String> {
    if path.is_empty() {
        return Vec::new();
    }
    
    match path[0].as_str() {
        "crate" => {
            // Absolute from crate root
            let mut result = vec!["crate".to_string()];
            result.extend(path[1..].iter().cloned());
            result
        }
        "super" => {
            // Parent module
            if current_module.len() <= 1 {
                return Vec::new(); // Can't go above crate
            }
            let mut result = current_module[..current_module.len() - 1].to_vec();
            // Handle multiple supers
            let mut remaining = &path[1..];
            while !remaining.is_empty() && remaining[0] == "super" {
                if result.len() <= 1 {
                    return Vec::new();
                }
                result.pop();
                remaining = &remaining[1..];
            }
            result.extend(remaining.iter().cloned());
            result
        }
        "self" => {
            // Current module
            let mut result = current_module.to_vec();
            result.extend(path[1..].iter().cloned());
            result
        }
        _ => {
            // Could be a sibling module or external crate
            // First, check if it's a known internal module
            let mut check_path = vec!["crate".to_string()];
            check_path.extend(path.iter().cloned());
            
            if tree.get_module(&check_path).is_some() {
                return check_path;
            }
            
            // Check if it's relative to current module
            let mut relative_path = current_module.to_vec();
            relative_path.extend(path.iter().cloned());
            
            if tree.get_module(&relative_path).is_some() {
                return relative_path;
            }
            
            // Assume external crate
            path.to_vec()
        }
    }
}

/// Check if a path refers to an internal module
fn is_internal_path(path: &[String]) -> bool {
    !path.is_empty() && path[0] == "crate"
}

/// Split a path into module and optional item
fn split_module_and_item(path: &[String], tree: &ModuleTree) -> (Vec<String>, Option<String>) {
    if path.is_empty() {
        return (Vec::new(), None);
    }
    
    // Try progressively shorter prefixes until we find a module
    for i in (1..=path.len()).rev() {
        let module_path = &path[..i];
        if tree.get_module(module_path).is_some() {
            let item = if i < path.len() {
                Some(path[i..].join("::"))
            } else {
                None
            };
            return (module_path.to_vec(), item);
        }
    }
    
    // If no module found, assume the whole thing minus last element is the module
    if path.len() > 1 {
        (path[..path.len() - 1].to_vec(), Some(path.last().unwrap().clone()))
    } else {
        (path.to_vec(), None)
    }
}
