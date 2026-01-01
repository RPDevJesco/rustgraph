use crate::module_tree::{Item, ItemKind, Module, ModuleTree, ReExport, Visibility};
use std::collections::HashMap;
use tree_sitter::{Node, Parser, Tree};

/// A use/import statement
#[derive(Debug, Clone)]
pub struct UseStatement {
    /// The path being imported, e.g., ["crate", "utils", "helper"]
    pub path: Vec<String>,
    
    /// The final item(s) being imported (could be multiple with {a, b})
    pub imports: Vec<ImportedItem>,
    
    /// Whether this is a `pub use` (re-export)
    pub is_pub: bool,
    
    /// Is it a glob import (use foo::*)
    pub is_glob: bool,
}

#[derive(Debug, Clone)]
pub struct ImportedItem {
    pub name: String,
    pub alias: Option<String>,  // `use foo as bar`
}

/// A qualified path found in code (e.g., foo::bar::baz())
#[derive(Debug, Clone)]
pub struct QualifiedPath {
    pub path: Vec<String>,
    pub span: (usize, usize),
}

/// All dependencies found in a module
#[derive(Debug, Clone)]
pub struct ModuleDependencies {
    pub module_path: Vec<String>,
    pub file_path: std::path::PathBuf,
    pub uses: Vec<UseStatement>,
    pub qualified_paths: Vec<QualifiedPath>,
    pub items: Vec<Item>,
    pub reexports: Vec<ReExport>,
    pub declared_mods: Vec<DeclaredMod>,
}

/// A mod declaration (mod foo; or pub mod foo;)
#[derive(Debug, Clone)]
pub struct DeclaredMod {
    pub name: String,
    pub is_pub: bool,
}

/// Parse all modules in the project
pub fn parse_project(tree: &ModuleTree) -> Result<HashMap<Vec<String>, ModuleDependencies>, Box<dyn std::error::Error>> {
    let mut results = HashMap::new();
    
    parse_module_recursive(&tree.root, &mut results)?;
    
    Ok(results)
}

fn parse_module_recursive(
    module: &Module,
    results: &mut HashMap<Vec<String>, ModuleDependencies>,
) -> Result<(), Box<dyn std::error::Error>> {
    let deps = parse_file(&module.file_path, &module.path)?;
    results.insert(module.path.clone(), deps);
    
    for child in &module.children {
        parse_module_recursive(child, results)?;
    }
    
    Ok(())
}

/// Parse a single Rust file
pub fn parse_file(
    path: &std::path::Path,
    module_path: &[String],
) -> Result<ModuleDependencies, Box<dyn std::error::Error>> {
    let source = std::fs::read_to_string(path)?;
    let tree = parse_source(&source)?;
    
    let mut uses = Vec::new();
    let mut qualified_paths = Vec::new();
    let mut items = Vec::new();
    let mut reexports = Vec::new();
    let mut declared_mods = Vec::new();
    
    let root = tree.root_node();
    
    // Walk the tree
    collect_from_node(
        root,
        &source,
        &mut uses,
        &mut qualified_paths,
        &mut items,
        &mut declared_mods,
    );
    
    // Extract re-exports from pub use statements
    for use_stmt in &uses {
        if use_stmt.is_pub {
            if use_stmt.is_glob {
                reexports.push(ReExport {
                    local_name: None,
                    target_path: use_stmt.path.clone(),
                    is_glob: true,
                });
            } else {
                for import in &use_stmt.imports {
                    let mut target = use_stmt.path.clone();
                    target.push(import.name.clone());
                    reexports.push(ReExport {
                        local_name: import.alias.clone().or_else(|| Some(import.name.clone())),
                        target_path: target,
                        is_glob: false,
                    });
                }
            }
        }
    }
    
    Ok(ModuleDependencies {
        module_path: module_path.to_vec(),
        file_path: path.to_path_buf(),
        uses,
        qualified_paths,
        items,
        reexports,
        declared_mods,
    })
}

fn parse_source(source: &str) -> Result<Tree, Box<dyn std::error::Error>> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into())?;
    
    parser
        .parse(source, None)
        .ok_or_else(|| "Failed to parse source".into())
}

fn collect_from_node(
    node: Node,
    source: &str,
    uses: &mut Vec<UseStatement>,
    qualified_paths: &mut Vec<QualifiedPath>,
    items: &mut Vec<Item>,
    declared_mods: &mut Vec<DeclaredMod>,
) {
    match node.kind() {
        "use_declaration" => {
            if let Some(use_stmt) = parse_use_declaration(node, source) {
                uses.push(use_stmt);
            }
        }
        "mod_item" => {
            if let Some(declared) = parse_mod_declaration(node, source) {
                declared_mods.push(declared);
            }
        }
        "function_item" => {
            if let Some(item) = parse_function_item(node, source) {
                items.push(item);
            }
        }
        "struct_item" => {
            if let Some(item) = parse_struct_item(node, source) {
                items.push(item);
            }
        }
        "enum_item" => {
            if let Some(item) = parse_enum_item(node, source) {
                items.push(item);
            }
        }
        "trait_item" => {
            if let Some(item) = parse_trait_item(node, source) {
                items.push(item);
            }
        }
        "const_item" => {
            if let Some(item) = parse_const_item(node, source) {
                items.push(item);
            }
        }
        "static_item" => {
            if let Some(item) = parse_static_item(node, source) {
                items.push(item);
            }
        }
        "type_item" => {
            if let Some(item) = parse_type_item(node, source) {
                items.push(item);
            }
        }
        "scoped_identifier" | "scoped_type_identifier" => {
            // Only collect if not inside a use_declaration
            if !is_inside_use(node) {
                if let Some(qp) = parse_scoped_path(node, source) {
                    qualified_paths.push(qp);
                }
            }
        }
        _ => {}
    }
    
    // Recurse into children
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_from_node(child, source, uses, qualified_paths, items, declared_mods);
    }
}

fn is_inside_use(node: Node) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if parent.kind() == "use_declaration" {
            return true;
        }
        current = parent.parent();
    }
    false
}

fn parse_use_declaration(node: Node, source: &str) -> Option<UseStatement> {
    let mut is_pub = false;
    let mut cursor = node.walk();
    
    // Check for visibility modifier
    for child in node.children(&mut cursor) {
        if child.kind() == "visibility_modifier" {
            is_pub = true;
            break;
        }
    }
    
    // Find the use argument (scoped_identifier, use_list, etc.)
    cursor.reset(node);
    for child in node.children(&mut cursor) {
        match child.kind() {
            "scoped_identifier" | "scoped_use_list" | "identifier" | "use_wildcard" => {
                return parse_use_path(child, source, is_pub);
            }
            _ => {}
        }
    }
    
    None
}

fn parse_use_path(node: Node, source: &str, is_pub: bool) -> Option<UseStatement> {
    let mut path = Vec::new();
    let mut imports = Vec::new();
    let mut is_glob = false;
    
    match node.kind() {
        "identifier" => {
            let name = node.utf8_text(source.as_bytes()).ok()?;
            imports.push(ImportedItem {
                name: name.to_string(),
                alias: None,
            });
        }
        "scoped_identifier" => {
            let parts = collect_scoped_path(node, source);
            if let Some((last, prefix)) = parts.split_last() {
                path = prefix.to_vec();
                imports.push(ImportedItem {
                    name: last.clone(),
                    alias: None,
                });
            }
        }
        "scoped_use_list" => {
            // Handle use foo::bar::{baz, qux}
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                match child.kind() {
                    "scoped_identifier" | "identifier" => {
                        path = collect_scoped_path(child, source);
                    }
                    "use_list" => {
                        parse_use_list(child, source, &mut imports, &mut is_glob);
                    }
                    _ => {}
                }
            }
        }
        "use_wildcard" => {
            // use foo::*
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "scoped_identifier" || child.kind() == "identifier" {
                    path = collect_scoped_path(child, source);
                }
            }
            is_glob = true;
        }
        _ => {}
    }
    
    Some(UseStatement {
        path,
        imports,
        is_pub,
        is_glob,
    })
}

fn parse_use_list(node: Node, source: &str, imports: &mut Vec<ImportedItem>, is_glob: &mut bool) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "identifier" => {
                let name = child.utf8_text(source.as_bytes()).unwrap_or_default();
                imports.push(ImportedItem {
                    name: name.to_string(),
                    alias: None,
                });
            }
            "use_as_clause" => {
                if let Some(import) = parse_use_as_clause(child, source) {
                    imports.push(import);
                }
            }
            "scoped_identifier" => {
                let parts = collect_scoped_path(child, source);
                if let Some(last) = parts.last() {
                    imports.push(ImportedItem {
                        name: last.clone(),
                        alias: None,
                    });
                }
            }
            "*" => {
                *is_glob = true;
            }
            _ => {}
        }
    }
}

fn parse_use_as_clause(node: Node, source: &str) -> Option<ImportedItem> {
    let mut cursor = node.walk();
    let children: Vec<_> = node.children(&mut cursor).collect();
    
    let name = children.first()?.utf8_text(source.as_bytes()).ok()?;
    let alias = children.last()?.utf8_text(source.as_bytes()).ok()?;
    
    Some(ImportedItem {
        name: name.to_string(),
        alias: Some(alias.to_string()),
    })
}

fn collect_scoped_path(node: Node, source: &str) -> Vec<String> {
    let mut parts = Vec::new();
    collect_path_parts(node, source, &mut parts);
    parts
}

fn collect_path_parts(node: Node, source: &str, parts: &mut Vec<String>) {
    match node.kind() {
        "identifier" | "crate" | "super" | "self" => {
            if let Ok(text) = node.utf8_text(source.as_bytes()) {
                parts.push(text.to_string());
            }
        }
        "scoped_identifier" | "scoped_type_identifier" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind() == "::" {
                    continue;
                }
                collect_path_parts(child, source, parts);
            }
        }
        _ => {
            if let Ok(text) = node.utf8_text(source.as_bytes()) {
                // Handle simple tokens
                if !text.contains("::") && !text.is_empty() {
                    parts.push(text.to_string());
                }
            }
        }
    }
}

fn parse_mod_declaration(node: Node, source: &str) -> Option<DeclaredMod> {
    let mut is_pub = false;
    let mut name = None;
    let mut has_body = false;
    
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match child.kind() {
            "visibility_modifier" => is_pub = true,
            "identifier" => {
                name = child.utf8_text(source.as_bytes()).ok().map(|s| s.to_string());
            }
            "declaration_list" => has_body = true,
            _ => {}
        }
    }
    
    // Only return for `mod foo;` declarations, not inline `mod foo { ... }`
    if !has_body {
        name.map(|n| DeclaredMod { name: n, is_pub })
    } else {
        None
    }
}

fn parse_scoped_path(node: Node, source: &str) -> Option<QualifiedPath> {
    let parts = collect_scoped_path(node, source);
    if parts.is_empty() {
        return None;
    }
    
    Some(QualifiedPath {
        path: parts,
        span: (node.start_byte(), node.end_byte()),
    })
}

fn get_visibility(node: Node, source: &str) -> Visibility {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "visibility_modifier" {
            let text = child.utf8_text(source.as_bytes()).unwrap_or_default();
            return match text {
                "pub" => Visibility::Public,
                s if s.contains("crate") => Visibility::Crate,
                s if s.contains("super") => Visibility::Super,
                s if s.contains("in") => Visibility::Restricted,
                _ => Visibility::Public,
            };
        }
    }
    Visibility::Private
}

fn parse_function_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Function,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_struct_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "type_identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Struct,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_enum_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "type_identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Enum,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_trait_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "type_identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Trait,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_const_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Const,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_static_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::Static,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}

fn parse_type_item(node: Node, source: &str) -> Option<Item> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "type_identifier" {
            let name = child.utf8_text(source.as_bytes()).ok()?.to_string();
            return Some(Item {
                name,
                kind: ItemKind::TypeAlias,
                visibility: get_visibility(node, source),
                span: (node.start_byte(), node.end_byte()),
            });
        }
    }
    None
}
