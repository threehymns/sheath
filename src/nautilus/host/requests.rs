use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::super::model::{Ask, Column, Item};
#[cfg(not(target_arch = "wasm32"))]
use super::super::parse::decode_text;
use super::super::parse::{parse, parse_attributes, parse_columns};
#[cfg(not(target_arch = "wasm32"))]
use super::super::paths::supported;
#[cfg(not(target_arch = "wasm32"))]
use super::super::scripts;
use super::Host;
use super::process::path_bytes;

impl Host {
    #[cfg(test)]
    pub fn files(&self, paths: &[PathBuf]) -> Result<Vec<Item>, String> {
        self.files_at(paths, self.generation(), None)
    }

    pub(in crate::nautilus) fn files_at(
        &self,
        paths: &[PathBuf],
        generation: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<Item>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let args = paths
            .iter()
            .map(|path| path_bytes(path))
            .collect::<Vec<_>>();
        Ok(parse(&self.request_at("files", &args, generation, cancel)?))
    }

    #[cfg(test)]
    pub fn background(&self, folder: &Path) -> Result<Vec<Item>, String> {
        self.background_at(folder, self.generation(), None)
    }

    pub(in crate::nautilus) fn background_at(
        &self,
        folder: &Path,
        generation: u64,
        cancel: Option<&AtomicBool>,
    ) -> Result<Vec<Item>, String> {
        Ok(parse(&self.request_at(
            "background",
            &[path_bytes(folder)],
            generation,
            cancel,
        )?))
    }

    #[cfg(test)]
    pub fn columns(&self) -> Result<Vec<Column>, String> {
        self.columns_at(self.generation())
    }

    pub(in crate::nautilus) fn columns_at(&self, generation: u64) -> Result<Vec<Column>, String> {
        Ok(parse_columns(&self.request_at(
            "columns",
            &[],
            generation,
            None,
        )?))
    }

    #[cfg(test)]
    pub fn attributes(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
    ) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
        self.attributes_at(attributes, paths, self.generation())
    }

    pub(in crate::nautilus) fn attributes_at(
        &self,
        attributes: &[String],
        paths: &[PathBuf],
        generation: u64,
    ) -> Result<HashMap<PathBuf, HashMap<String, String>>, String> {
        if attributes.is_empty() || paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut args = vec![attributes.len().to_string().into_bytes()];
        args.extend(
            attributes
                .iter()
                .map(|attribute| attribute.as_bytes().to_vec()),
        );
        args.extend(paths.iter().map(|path| path_bytes(path)));
        Ok(parse_attributes(&self.request_at(
            "attributes",
            &args,
            generation,
            None,
        )?))
    }

    /// Runs an extension item's callback in the long-lived host, on the provider instance that
    /// offered it, and reports whether the host accepted the action. Scripts start directly.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::nautilus) fn activate(&self, item: &Item, ask: &Ask) -> Result<(), String> {
        let generation = self.generation();
        self.activate_at(item, ask, generation)
    }

    /// Runs a click only while the host generation that offered its item is still current.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::nautilus) fn activate_at(
        &self,
        item: &Item,
        ask: &Ask,
        generation: u64,
    ) -> Result<(), String> {
        if !item.children.is_empty() {
            return Ok(());
        }
        if let Some(script) = &item.script {
            return scripts::run(item, script, ask.selected(), ask.folder());
        }
        if !supported() {
            return Err("Nautilus extensions are only available on Linux.".into());
        }
        let mode: &[u8] = match ask {
            Ask::Files { .. } => b"files",
            Ask::Folder(_) => b"background",
        };
        let mut args = vec![
            mode.to_vec(),
            path_bytes(&item.extension),
            item.provider.to_string().into_bytes(),
            item.position.to_string().into_bytes(),
            item.name_bytes.clone(),
            item.token.as_bytes().to_vec(),
        ];
        args.extend(ask.targets().iter().map(|path| path_bytes(path)));
        let out = match self.send_request("activate", &args, generation, None) {
            Ok(out) => out,
            Err(err) if err.contains("took too long") => {
                return Err("A Nautilus extension took too long to answer. The action may still be running."
                    .into());
            }
            Err(err) => return Err(err),
        };
        if let Some(rest) = out.strip_prefix("fail\t") {
            return Err(decode_text(rest.trim_end_matches('\n')));
        }
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub(in crate::nautilus) fn activate(&self, _item: &Item, _ask: &Ask) -> Result<(), String> {
        Err("A browser tab has no Nautilus extensions.".into())
    }
}
