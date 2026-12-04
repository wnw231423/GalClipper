use crate::adapter::{AdapterStatus, GameAdapter};
use std::env;
use std::path::Path;

/// Registry of available [`GameAdapter`] implementations.
#[derive(Default)]
pub struct GameRegistry {
    adapters: Vec<Box<dyn GameAdapter>>,
}

impl GameRegistry {
    pub fn new() -> Self {
        Self {
            adapters: Vec::new(),
        }
    }

    pub fn register(&mut self, adapter: Box<dyn GameAdapter>) {
        self.adapters.push(adapter);
    }

    pub fn list(&self) -> impl Iterator<Item = &dyn GameAdapter> {
        self.adapters.iter().map(|a| a.as_ref())
    }

    pub fn find(&self, id_or_alias: &str) -> Option<&dyn GameAdapter> {
        self.adapters.iter().find_map(|adapter| {
            let desc = adapter.descriptor();
            if desc.id.eq_ignore_ascii_case(id_or_alias)
                || desc
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(id_or_alias))
            {
                Some(adapter.as_ref())
            } else {
                None
            }
        })
    }

    pub fn detect_by_path(&self, path: &Path) -> Option<&dyn GameAdapter> {
        let mut matched = None;
        for adapter in &self.adapters {
            if matches!(adapter.capabilities().status, AdapterStatus::Planned { .. }) {
                continue;
            }
            if adapter.matches_game_path(path) {
                if matched.is_some() {
                    return None;
                }
                matched = Some(adapter.as_ref());
            }
        }
        matched
    }

    pub fn resolve(
        &self,
        explicit_adapter: Option<&str>,
        game_path: Option<&Path>,
    ) -> Result<&dyn GameAdapter, String> {
        let available = || {
            let ids: Vec<_> = self.list().map(|a| a.descriptor().id).collect();
            if ids.is_empty() {
                "无可用游戏适配器".to_owned()
            } else {
                ids.join(", ")
            }
        };

        if let Some(name) = explicit_adapter {
            return self
                .find(name)
                .ok_or_else(|| format!("未知游戏适配器：{name}（可用：{}）", available()));
        }

        if let Some(env_adapter) = env::var_os("GALC_ADAPTER").filter(|s| !s.is_empty()) {
            let name = env_adapter.to_string_lossy();
            return self.find(name.as_ref()).ok_or_else(|| {
                format!(
                    "环境变量 GALC_ADAPTER 指定的适配器无效：{name}（可用：{}）",
                    available()
                )
            });
        }

        if let Some(path) = game_path
            && let Some(adapter) = self.detect_by_path(path)
        {
            return Ok(adapter);
        }

        let ready: Vec<&dyn GameAdapter> = self
            .adapters
            .iter()
            .filter(|a| a.capabilities().status == AdapterStatus::Ready)
            .map(|a| a.as_ref())
            .collect();

        if ready.len() == 1 {
            return Ok(ready[0]);
        }

        if self.adapters.is_empty() {
            return Err("未注册任何游戏适配器".into());
        }

        let ready_ids: Vec<_> = ready.iter().map(|a| a.descriptor().id).collect();
        if ready_ids.is_empty() {
            Err(format!("当前没有已就绪的游戏适配器（已注册：{}）", available()))
        } else {
            Err(format!(
                "存在多个可用游戏适配器，请使用 --adapter <id> 指定（可用：{}）",
                ready_ids.join(", ")
            ))
        }
    }
}
