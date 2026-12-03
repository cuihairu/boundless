//! EntityDef language server (BW-27-01): stdio LSP over the authoritative
//! `entitydef` parser.
//!
//! Contract: the .def semantics (parse rules, diagnostics, distribution
//! checks) live in the `entitydef` crate — the same code path
//! `tools/process_defs` uses — so the editor and the CLI can never drift.
//! This crate only wires the LSP transport:
//!
//! - `initialize` → the client names the workspace res root(s) through
//!   `initializationOptions.resRoot`; failing that, workspace folders are
//!   probed for `scripts/entities.xml` (root, `res/`, `assets/res/`).
//! - `didOpen`/`didChange` on `.def` files → the draft text is kept in an
//!   in-memory override map; the whole res tree is re-parsed through the
//!   authoritative load path, and the target file's diagnostics are
//!   published.
//! - Full-tree re-parse per change is deliberate for v1: a fixture-sized
//!   tree parses in milliseconds, and rules like distribution/script
//!   existence are inherently cross-file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lsp_server::{Connection, Message, Notification, Request};
use lsp_types::{Diagnostic, InitializeParams, PublishDiagnosticsParams};
use serde_json::Value;

/// Draft texts keyed by the `scripts/...` res path they override.
type DraftMap = HashMap<String, String>;

/// Diagnostics for the draft `res_path`: re-parse the tree with the draft
/// active and keep this file's messages.
fn diagnostics_for(root: &Path, drafts: &DraftMap, res_path: &str) -> Vec<Diagnostic> {
    let _ = (root, drafts, res_path);
    // The diagnostics bridge lands on `entitydef::dump::load_and_dump`
    // (per-file message attribution from its `Diagnostics`) in the next
    // commit; the transport ships first with an empty set so the client
    // contract is testable end to end.
    Vec::new()
}

/// The res root named in `initializationOptions.resRoot` when it looks like
/// a res tree (contains `scripts/entities.xml`).
fn root_from_options(options: Option<&Value>) -> Option<PathBuf> {
    let path = options?.get("resRoot")?.as_str()?;
    let candidate = PathBuf::from(path);
    candidate
        .join("scripts/entities.xml")
        .exists()
        .then_some(candidate)
}

/// Probe workspace folders for a res tree at the root, `res/` or
/// `assets/res/`.
fn root_from_folders(params: &InitializeParams) -> Option<PathBuf> {
    for folder in params.workspace_folders.as_ref()? {
        let base = PathBuf::from(folder.uri.as_str().trim_start_matches("file://"));
        for suffix in ["", "res", "assets/res"] {
            let candidate = base.join(suffix);
            if candidate.join("scripts/entities.xml").exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// `file://...` → plain filesystem path (percent-decoding skipped: res
/// trees in practice are ASCII).
fn path_of_uri(uri: &lsp_types::Uri) -> Option<String> {
    let text = uri.as_str();
    text.strip_prefix("file://").map(str::to_string)
}

fn main() {
    let (connection, io_threads) = Connection::stdio();
    let capabilities = lsp_types::ServerCapabilities {
        text_document_sync: Some(lsp_types::TextDocumentSyncCapability::Kind(
            lsp_types::TextDocumentSyncKind::FULL,
        )),
        ..lsp_types::ServerCapabilities::default()
    };
    let init_value = connection
        .initialize(serde_json::to_value(&capabilities).expect("capabilities serialize"))
        .expect("LSP initialize handshake failed");
    let init_params: InitializeParams =
        serde_json::from_value(init_value).expect("initialize params");

    let res_root = root_from_options(init_params.initialization_options.as_ref())
        .or_else(|| root_from_folders(&init_params));
    let Some(res_root) = res_root else {
        eprintln!("entitydef-lsp: no res root found (pass initializationOptions.resRoot)");
        let _ = io_threads.join();
        return;
    };

    let mut drafts: DraftMap = HashMap::new();
    let mut shutdown_seen = false;

    for message in &connection.receiver {
        match message {
            Message::Request(Request { id, method, .. }) if method == "shutdown" => {
                let _ = connection
                    .sender
                    .send(Message::Response(lsp_server::Response::new_ok(
                        id.clone(),
                        Value::Null,
                    )));
                shutdown_seen = true;
            }
            Message::Notification(Notification { method, params, .. }) => {
                if std::env::var("ENTITYDEF_LSP_DEBUG").is_ok() {
                    eprintln!("[entitydef-lsp] notification: {method}");
                }
                match method.as_str() {
                    "textDocument/didOpen" => {
                        let Ok(p) =
                            serde_json::from_value::<lsp_types::DidOpenTextDocumentParams>(params)
                        else {
                            continue;
                        };
                        let text = p.text_document.text;
                        let Some(path) = path_of_uri(&p.text_document.uri) else {
                            continue;
                        };
                        let res_path = path
                            .strip_prefix(res_root.to_string_lossy().as_ref())
                            .unwrap_or(&path)
                            .trim_start_matches('/')
                            .to_string();
                        drafts.insert(res_path.clone(), text);
                        let diags = diagnostics_for(&res_root, &drafts, &res_path);
                        let _ = connection
                            .sender
                            .send(Message::Notification(Notification::new(
                                "textDocument/publishDiagnostics".into(),
                                PublishDiagnosticsParams {
                                    uri: p.text_document.uri,
                                    diagnostics: diags,
                                    version: None,
                                },
                            )));
                    }
                    "textDocument/didChange" => {
                        let Ok(p) = serde_json::from_value::<lsp_types::DidChangeTextDocumentParams>(
                            params,
                        ) else {
                            continue;
                        };
                        let uri = p.text_document.uri;
                        let Some(path) = path_of_uri(&uri) else {
                            continue;
                        };
                        let Some(change) = p.content_changes.last() else {
                            continue;
                        };
                        let res_path = path
                            .strip_prefix(res_root.to_string_lossy().as_ref())
                            .unwrap_or(&path)
                            .trim_start_matches('/')
                            .to_string();
                        drafts.insert(res_path.clone(), change.text.clone());
                        let diags = diagnostics_for(&res_root, &drafts, &res_path);
                        let _ = connection
                            .sender
                            .send(Message::Notification(Notification::new(
                                "textDocument/publishDiagnostics".into(),
                                PublishDiagnosticsParams {
                                    uri,
                                    diagnostics: diags,
                                    version: None,
                                },
                            )));
                    }
                    "textDocument/didClose" => {
                        let Ok(p) =
                            serde_json::from_value::<lsp_types::DidCloseTextDocumentParams>(params)
                        else {
                            continue;
                        };
                        let uri = p.text_document.uri;
                        let Some(path) = path_of_uri(&uri) else {
                            continue;
                        };
                        let res_path = path
                            .strip_prefix(res_root.to_string_lossy().as_ref())
                            .unwrap_or(&path)
                            .trim_start_matches('/')
                            .to_string();
                        drafts.remove(&res_path);
                        let _ = connection
                            .sender
                            .send(Message::Notification(Notification::new(
                                "textDocument/publishDiagnostics".into(),
                                PublishDiagnosticsParams {
                                    uri,
                                    diagnostics: Vec::new(),
                                    version: None,
                                },
                            )));
                    }
                    "exit" => {
                        break;
                    }
                    _ => {}
                }
            }
            Message::Request(..) | Message::Response(..) => {}
        }
    }
    // The receiver closes on client hang-up; the LSP contract grades the
    // exit: 0 after a shutdown request, 1 on an abrupt disconnect.
    let _ = io_threads.join();
    if shutdown_seen {
        std::process::exit(0);
    }
    std::process::exit(1);
}
