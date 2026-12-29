#![recursion_limit = "512"]

mod arena;
mod blueprint;
mod bridge;
mod catalog;
mod history;
mod mcp;
mod player;
mod twld;
mod wld;
mod world_dyn;
mod world_query;

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 2 && args[1] == "clone" {
        if args.len() < 4 {
            eprintln!("Usage: terra-mcp clone <source.wld> <new_name>");
            std::process::exit(1);
        }
        match arena::clone_world(Path::new(&args[2]), &args[3]) {
            Ok(entry) => {
                println!("{}", serde_json::to_string_pretty(&entry).unwrap());
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if args.len() >= 3 && args[1] == "label-chests" {
        match arena::label_chests(Path::new(&args[2]), args.get(3).map(String::as_str)) {
            Ok(r) => println!("{}", serde_json::to_string_pretty(&r).unwrap()),
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        return;
    }

    if let Err(e) = mcp::run_stdio_server() {
        eprintln!("MCP server error: {e}");
        std::process::exit(1);
    }
}
