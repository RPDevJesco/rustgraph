mod graph;
mod module_tree;
mod parser;
mod resolve;

use clap::Parser as ClapParser;
use std::path::PathBuf;

#[derive(ClapParser, Debug)]
#[command(name = "rustgraph")]
#[command(about = "Generate dependency graphs for Rust projects")]
struct Args {
    /// Path to the Rust project root (containing Cargo.toml)
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Output format: dot, json, or text
    #[arg(short, long, default_value = "dot")]
    format: String,

    /// Show item-level dependencies (functions, structs, etc.)
    #[arg(short, long)]
    items: bool,

    /// Output file (stdout if not specified)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    // Find the src directory
    let src_path = if args.path.join("src").exists() {
        args.path.join("src")
    } else if args.path.ends_with("src") {
        args.path.clone()
    } else {
        eprintln!("Could not find src directory in {:?}", args.path);
        std::process::exit(1);
    };

    // Build the module tree
    let module_tree = module_tree::build_module_tree(&src_path)?;

    // Parse all modules for dependencies
    let dependencies = parser::parse_project(&module_tree)?;

    // Resolve re-exports and aliases
    let resolved = resolve::resolve_dependencies(&module_tree, &dependencies)?;

    // Build and output the graph
    let graph = graph::build_graph(&resolved, args.items);
    let output = match args.format.as_str() {
        "dot" => graph::to_dot(&graph),
        "json" => graph::to_json(&graph)?,
        "text" => graph::to_text(&graph),
        _ => {
            eprintln!("Unknown format: {}", args.format);
            std::process::exit(1);
        }
    };

    match args.output {
        Some(path) => std::fs::write(path, output)?,
        None => print!("{}", output),
    }

    Ok(())
}
