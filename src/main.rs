// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! quilt — Debian-style patch-series stack manager.

use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sigmaos_quilt::Quilt;

const USAGE: &str = "usage: quilt [options] <command> [args]\n\
\x20  series                 list all patches in order\n\
\x20  applied                list currently applied patches\n\
\x20  top                     topmost applied patch\n\
\x20  next                    next patch to be applied\n\
\x20  push                    apply next patch in series\n\
\x20  pop                     reverse-apply topmost patch\n\
\x20  push -a | pop -a        apply/reverse all remaining/applied\n\
\x20  new NAME                create a new patch entry\n\
\x20  delete NAME             remove patch from series and disk\n\
\x20  rename OLD NEW          rename a patch\n\
\x20  import NAME FILE        import an external patch file\n\
\x20  missing                 list series entries lacking patch files\n\
\x20options:\n\
\x20      --root=DIR          tree root (default: current directory)\n\
\x20      --patches=DIR       patches dir (default <root>/patches)\n\
\x20      --pc=DIR            state dir (default <root>/.pc)\n\
\x20  -h, --help              this help\n";

fn main() -> ExitCode {
    let mut root = PathBuf::from(".");
    let mut patches: Option<PathBuf> = None;
    let mut pc: Option<PathBuf> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut all_flag = false;

    for arg in env::args().skip(1) {
        if arg == "-h" || arg == "--help" {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        } else if let Some(v) = arg.strip_prefix("--root=") {
            root = PathBuf::from(v);
        } else if let Some(v) = arg.strip_prefix("--patches=") {
            patches = Some(PathBuf::from(v));
        } else if let Some(v) = arg.strip_prefix("--pc=") {
            pc = Some(PathBuf::from(v));
        } else if arg == "-a" || arg == "--all" {
            all_flag = true;
        } else if arg.starts_with('-') {
            eprintln!("quilt: unknown option {arg}");
            eprint!("{USAGE}");
            return ExitCode::from(2);
        } else {
            positional.push(arg);
        }
    }

    let q = match (patches, pc) {
        (Some(p), Some(c)) => Quilt::with_dirs(&root, &p, &c),
        (Some(p), None) => Quilt::with_dirs(&root, &p, &root.join(".pc")),
        (None, Some(c)) => Quilt::with_dirs(&root, &root.join("patches"), &c),
        (None, None) => Quilt::open(&root),
    };

    let Some(cmd) = positional.first().map(|s| s.as_str()) else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    let rest = &positional[1..];

    let result: Result<String, sigmaos_quilt::QlError> = match cmd {
        "series" => q.series().map(|v| v.join("\n") + "\n"),
        "applied" => q
            .applied()
            .map(|v| v.join("\n") + if v.is_empty() { "" } else { "\n" }),
        "top" => q.top().map(|o| o.unwrap_or_default() + "\n"),
        "next" => q.next().map(|o| o.unwrap_or_default() + "\n"),
        "push" => {
            if all_flag {
                q.push_all()
                    .map(|v| v.join("\n") + if v.is_empty() { "" } else { "\n" })
            } else {
                q.push().map(|n| format!("{n}\n"))
            }
        }
        "pop" => {
            if all_flag {
                q.pop_all()
                    .map(|v| v.join("\n") + if v.is_empty() { "" } else { "\n" })
            } else {
                q.pop().map(|n| format!("{n}\n"))
            }
        }
        "new" => {
            let Some(n) = rest.first() else {
                eprintln!("quilt: new requires a patch name");
                return ExitCode::from(2);
            };
            q.create(n).map(|_| format!("{n}\n"))
        }
        "delete" => {
            let Some(n) = rest.first() else {
                eprintln!("quilt: delete requires a patch name");
                return ExitCode::from(2);
            };
            q.delete(n).map(|_| String::new())
        }
        "rename" => {
            if rest.len() < 2 {
                eprintln!("quilt: rename requires OLD NEW");
                return ExitCode::from(2);
            }
            q.rename(&rest[0], &rest[1]).map(|_| String::new())
        }
        "import" => {
            if rest.len() < 2 {
                eprintln!("quilt: import requires NAME FILE");
                return ExitCode::from(2);
            }
            q.import(&rest[0], Path::new(&rest[1]))
                .map(|_| String::new())
        }
        "missing" => q
            .missing()
            .map(|v| v.join("\n") + if v.is_empty() { "" } else { "\n" }),
        _ => {
            eprintln!("quilt: unknown command {cmd:?}");
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(s) => {
            print!("{s}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("quilt: {e}");
            ExitCode::FAILURE
        }
    }
}
