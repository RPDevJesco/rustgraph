use crate::resolve::{DependencyKind, ResolvedProject};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::dot::{Config, Dot};
use serde::Serialize;
use std::collections::HashMap;

/// A node in the dependency graph
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct GraphNode {
    /// Full path like "crate::utils::parser"
    pub path: String,
    
    /// Short name like "parser"
    pub name: String,
    
    /// Whether this is an item (function, struct) or module
    pub is_item: bool,
}

/// An edge in the dependency graph
#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub kind: String,
}

/// The dependency graph
pub struct DependencyGraph {
    pub graph: DiGraph<GraphNode, GraphEdge>,
    pub node_indices: HashMap<String, NodeIndex>,
}

/// Build the dependency graph from resolved dependencies
pub fn build_graph(project: &ResolvedProject, include_items: bool) -> DependencyGraph {
    let mut graph = DiGraph::new();
    let mut node_indices = HashMap::new();
    
    // Add all modules as nodes first
    add_modules_recursive(&project.module_tree.root, &mut graph, &mut node_indices);
    
    // Add dependencies as edges
    for dep in &project.dependencies {
        // Skip item-level deps if not requested
        if !include_items && dep.item.is_some() {
            // Still add module-level dependency
            let from_path = dep.from_module.join("::");
            let to_path = dep.to_module.join("::");
            
            add_edge(&from_path, &to_path, &dep.kind, &mut graph, &mut node_indices);
            continue;
        }
        
        let from_path = dep.from_module.join("::");
        let to_path = if let Some(item) = &dep.item {
            format!("{}::{}", dep.to_module.join("::"), item)
        } else {
            dep.to_module.join("::")
        };
        
        // Ensure target node exists (might be an item)
        if !node_indices.contains_key(&to_path) && dep.item.is_some() {
            let node = GraphNode {
                path: to_path.clone(),
                name: dep.item.clone().unwrap_or_default(),
                is_item: true,
            };
            let idx = graph.add_node(node);
            node_indices.insert(to_path.clone(), idx);
        }
        
        add_edge(&from_path, &to_path, &dep.kind, &mut graph, &mut node_indices);
    }
    
    DependencyGraph { graph, node_indices }
}

fn add_modules_recursive(
    module: &crate::module_tree::Module,
    graph: &mut DiGraph<GraphNode, GraphEdge>,
    node_indices: &mut HashMap<String, NodeIndex>,
) {
    let path = module.path.join("::");
    
    if !node_indices.contains_key(&path) {
        let node = GraphNode {
            path: path.clone(),
            name: module.name.clone(),
            is_item: false,
        };
        let idx = graph.add_node(node);
        node_indices.insert(path, idx);
    }
    
    for child in &module.children {
        add_modules_recursive(child, graph, node_indices);
    }
}

fn add_edge(
    from: &str,
    to: &str,
    kind: &DependencyKind,
    graph: &mut DiGraph<GraphNode, GraphEdge>,
    node_indices: &mut HashMap<String, NodeIndex>,
) {
    // Don't add self-loops
    if from == to {
        return;
    }
    
    let from_idx = match node_indices.get(from) {
        Some(idx) => *idx,
        None => return,
    };
    
    let to_idx = match node_indices.get(to) {
        Some(idx) => *idx,
        None => return,
    };
    
    let edge = GraphEdge {
        kind: match kind {
            DependencyKind::ModuleImport => "import".to_string(),
            DependencyKind::ItemImport => "item_import".to_string(),
            DependencyKind::QualifiedPath => "qualified".to_string(),
            DependencyKind::ReExport => "reexport".to_string(),
        },
    };
    
    // Check if edge already exists
    if graph.find_edge(from_idx, to_idx).is_none() {
        graph.add_edge(from_idx, to_idx, edge);
    }
}

/// Export graph to DOT format
pub fn to_dot(graph: &DependencyGraph) -> String {
    let dot = Dot::with_attr_getters(
        &graph.graph,
        &[Config::EdgeNoLabel, Config::NodeNoLabel],
        &|_, edge| {
            let kind = &edge.weight().kind;
            match kind.as_str() {
                "import" => "color=blue".to_string(),
                "item_import" => "color=green, style=dashed".to_string(),
                "qualified" => "color=gray, style=dotted".to_string(),
                "reexport" => "color=orange, style=bold".to_string(),
                _ => "".to_string(),
            }
        },
        &|_, (_, node)| {
            let shape = if node.is_item { "ellipse" } else { "box" };
            let color = if node.is_item { "lightgreen" } else { "lightblue" };
            format!(
                "label=\"{}\" shape={} style=filled fillcolor={}",
                node.name, shape, color
            )
        },
    );
    
    format!("{:?}", dot)
}

/// Export graph to JSON format
pub fn to_json(graph: &DependencyGraph) -> Result<String, Box<dyn std::error::Error>> {
    #[derive(Serialize)]
    struct JsonGraph {
        nodes: Vec<JsonNode>,
        edges: Vec<JsonEdge>,
    }
    
    #[derive(Serialize)]
    struct JsonNode {
        id: String,
        name: String,
        is_item: bool,
    }
    
    #[derive(Serialize)]
    struct JsonEdge {
        from: String,
        to: String,
        kind: String,
    }
    
    let nodes: Vec<_> = graph.graph.node_weights()
        .map(|n| JsonNode {
            id: n.path.clone(),
            name: n.name.clone(),
            is_item: n.is_item,
        })
        .collect();
    
    let edges: Vec<_> = graph.graph.edge_indices()
        .filter_map(|e| {
            let (from, to) = graph.graph.edge_endpoints(e)?;
            let from_node = graph.graph.node_weight(from)?;
            let to_node = graph.graph.node_weight(to)?;
            let edge = graph.graph.edge_weight(e)?;
            Some(JsonEdge {
                from: from_node.path.clone(),
                to: to_node.path.clone(),
                kind: edge.kind.clone(),
            })
        })
        .collect();
    
    let json_graph = JsonGraph { nodes, edges };
    Ok(serde_json::to_string_pretty(&json_graph)?)
}

pub fn find_orphans(graph: &DependencyGraph) -> Vec<&str> {
    graph.graph.node_indices()
        .filter(|&idx| {
            // No incoming edges and not the crate root
            graph.graph.neighbors_directed(idx, petgraph::Direction::Incoming).count() == 0
                && graph.graph[idx].name != "crate"
        })
        .map(|idx| graph.graph[idx].name.as_str())
        .collect()
}

/// Export graph to simple text format
pub fn to_text(graph: &DependencyGraph) -> String {
    let mut output = String::new();
    
    output.push_str("=== Module Dependency Graph ===\n\n");
    
    // Group by source module
    let mut deps_by_source: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    
    for edge_idx in graph.graph.edge_indices() {
        if let Some((from, to)) = graph.graph.edge_endpoints(edge_idx) {
            if let (Some(from_node), Some(to_node), Some(edge)) = (
                graph.graph.node_weight(from),
                graph.graph.node_weight(to),
                graph.graph.edge_weight(edge_idx),
            ) {
                deps_by_source
                    .entry(&from_node.path)
                    .or_default()
                    .push((&to_node.path, &edge.kind));
            }
        }
    }
    
    let mut sources: Vec<_> = deps_by_source.keys().collect();
    sources.sort();
    
    for source in sources {
        output.push_str(&format!("{}\n", source));
        
        if let Some(deps) = deps_by_source.get(source) {
            let mut deps: Vec<_> = deps.iter().collect();
            deps.sort();
            
            for (target, kind) in deps {
                output.push_str(&format!("  → {} ({})\n", target, kind));
            }
        }
        output.push('\n');
    }
    
    // Statistics
    let module_count = graph.graph.node_weights().filter(|n| !n.is_item).count();
    let item_count = graph.graph.node_weights().filter(|n| n.is_item).count();
    let edge_count = graph.graph.edge_count();
    
    output.push_str(&format!("\n=== Statistics ===\n"));
    output.push_str(&format!("Modules: {}\n", module_count));
    output.push_str(&format!("Items: {}\n", item_count));
    output.push_str(&format!("Dependencies: {}\n", edge_count));
    
    output
}
