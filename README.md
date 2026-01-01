# rustgraph

A dependency graph generator for Rust projects. Analyzes your codebase and produces visual or machine-readable graphs showing how modules and items depend on each other.

Uses [tree-sitter](https://tree-sitter.github.io/) for fast, error-tolerant parsing - works even on incomplete or broken code.

## Installation

```bash
cargo install --path .
```

Or build from source:

```bash
cargo build --release
./target/release/rustgraph --help
```

## Usage

```bash
# Analyze current directory, output DOT format
rustgraph .

# Analyze a specific project
rustgraph /path/to/rust/project

# Different output formats
./rustgraph.exe /path/to/rust/project --format json --output deps.dot      # Graphviz DOT (default)
./rustgraph.exe /path/to/rust/project --format json --output deps.text     # Human-readable
./rustgraph.exe /path/to/rust/project --format json --output deps.json     # Machine-readable

# Include item-level dependencies (functions, structs, etc.)
rustgraph . --items

# Save to file
rustgraph . --output deps.dot
```

### Generating Visual Graphs

Pipe DOT output to Graphviz:

```bash
# SVG (recommended)
rustgraph . | dot -Tsvg -o deps.svg

# PNG
rustgraph . | dot -Tpng -o deps.png

# PDF
rustgraph . | dot -Tpdf -o deps.pdf
```

## What It Tracks

| Pattern | Example | Tracked As |
|---------|---------|------------|
| Use statements | `use crate::foo::bar` | import |
| Item imports | `use crate::foo::MyStruct` | item_import |
| Qualified paths | `foo::bar::baz()` | qualified |
| Re-exports | `pub use foo::bar` | reexport |
| Parent refs | `use super::foo` | resolved to actual module |
| Self refs | `use self::bar` | resolved to actual module |

## Output Formats

### DOT (Graphviz)

```dot
digraph {
    0 [ label="crate" shape=box style=filled fillcolor=lightblue]
    1 [ label="utils" shape=box style=filled fillcolor=lightblue]
    2 [ label="api" shape=box style=filled fillcolor=lightblue]
    1 -> 2 [ color=blue]
}
```

Edge colors:
- **Blue** - module import
- **Green (dashed)** - item import
- **Gray (dotted)** - qualified path in code
- **Orange (bold)** - re-export

### Text

```
=== Module Dependency Graph ===

crate::api::handlers
  → crate::api::models (item_import)
  → crate::utils (import)

crate::utils
  → crate::utils::helpers (reexport)

=== Statistics ===
Modules: 8
Items: 0
Dependencies: 5
```

### JSON

```json
{
   "nodes": [
      { "id": "crate::utils", "name": "utils", "is_item": false }
   ],
   "edges": [
      { "from": "crate::api", "to": "crate::utils", "kind": "import" }
   ]
}
```

## How It Works

1. **Module Discovery** - Walks from `lib.rs` or `main.rs`, following Rust's module conventions (`foo.rs` or `foo/mod.rs`)

2. **Parsing** - Uses tree-sitter-rust to extract:
   - `use` declarations
   - `mod` declarations
   - Qualified paths in code (`foo::bar::baz`)
   - Item definitions (functions, structs, enums, traits)

3. **Resolution** - Resolves `crate::`, `super::`, `self::` to actual module paths and follows `pub use` re-exports to find the true source

4. **Graph Construction** - Builds a directed graph with petgraph, deduplicates edges

## Limitations

- **File-based discovery** - Finds modules by file structure, not by parsing `mod` declarations. May include orphaned files that aren't actually compiled.

- **No semantic analysis** - Doesn't resolve types or trait implementations. Can't track dependencies through generic bounds or trait objects.

- **No external crates** - Only tracks internal project dependencies. External crate usage is ignored.

- **No proc macros** - Can't see what code procedural macros generate.

- **No conditional compilation** - Doesn't evaluate `#[cfg(...)]` attributes. All modules are included regardless of target platform.

## Example Output

Running on a bare-metal OS kernel:

```
crate::arch::x86::idt
  → crate::arch::x86::gdt (item_import)
  → crate::arch::x86::io (qualified)
  → crate::arch::x86::pic (item_import)
  → crate::drivers::keyboard (qualified)
  → crate::drivers::mouse (qualified)

crate::gameboy::cpu
  → crate::gameboy::mbc (import)
  → crate::gameboy::mmu (import)
  → crate::gameboy::register (item_import)

=== Statistics ===
Modules: 76
Items: 0
Dependencies: 110
```

## License

MIT
