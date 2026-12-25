//! Files nobody meant to write: `import` reads them without a panic, and every edit it
//! proposes fits the text and leaves the file of the same kind.

use super::document::Document;
use super::scan;
use crate::test_util::Damage;
use std::path::Path;

const PIECES: [&[u8]; 16] = [
    b"\"",
    b"'",
    b"\\",
    b"\n",
    b"\r",
    b"=",
    b"#",
    b"{",
    b"}",
    b"[",
    b"\\u0022",
    b"[azukari:",
    b"secret://a/b",
    "ç€😀".as_bytes(),
    b"\0",
    b"\"env\": {\"A_KEY\": \"sk-xxxxxxxxxxxx\"}, ",
];

const ENV: &str = "# keys\nGITHUB_TOKEN=xxxxxxxxxxxx  \nexport A_KEY='yy yy#yyyy'\r\nCITY=Campinas\n\
    OLD_KEY=secret://figma/api-key\nNEW_KEY=[azukari:NEW_KEY:k7m2q9x4]\nLAST_KEY=\"zzzzzzzzz\"";

const MCP: &str = r#"{"note": "caf\u00e9", "mcpServers": {
  "figma": {"type": "stdio", "command": "npx", "args": ["-y", "figma-mcp", "--key=xxxxxxxxxxxx"],
            "env": {"FIGMA_API_KEY": "xxxxxxxxxxxx", "OLD": "secret://figma/api-key"}},
  "wrapped": {"command": "azukari", "args": ["--env", "A_KEY", "--", "npx"], "env": {"A_KEY": "yyyyyyyyyyyy"}},
  "remote": {"type": "http", "headers": {"Authorization": "Bearer yyyyyyyyyyyy"}}}}"#;

const YAML: &str = "deploy:\n  token: secret://cloudflare/api-token\n  other: 'secret://a/b'\n  third: [azukari:k7m2q9x4]\n";

fn rendered(document: &Document, text: &str) -> String {
    let references: Vec<_> = (0..document.moves.len())
        .map(|at| Some(format!("[azukari:A_KEY:{at:08}]")))
        .collect();
    match document.render(text, &references) {
        Some(new) => new.to_string(),
        None => panic!("the edits do not fit:\n{text}"),
    }
}

#[test]
fn a_damaged_file_is_read_without_a_panic_and_its_edits_fit() {
    let mut damage = Damage::new(0x0a2c_4a12);
    let all = ["A_KEY".to_owned(), "FIGMA_API_KEY".to_owned()];
    let mut edited = 0;
    for (name, sample) in [(".env", ENV), (".mcp.json", MCP), ("deploy.yaml", YAML)] {
        for _ in 0..8_000 {
            let bytes = damage.spoil(sample.as_bytes(), &PIECES);
            let text = String::from_utf8_lossy(&bytes);
            for names in [&[][..], &all[..]] {
                let Ok(document) = scan(Path::new(name), &text, names) else {
                    continue;
                };
                if document.moves.is_empty() && document.wraps.is_empty() {
                    continue;
                }
                let new = rendered(&document, &text);
                match scan(Path::new(name), &new, names) {
                    Ok(after) => assert_eq!(after.kind, document.kind, "{text}\n---\n{new}"),
                    Err(error) => panic!("{error:?}:\n{text}\n---\n{new}"),
                }
                edited += 1;
            }
        }
    }
    assert!(edited > 10_000, "only {edited} had something to edit");
}
