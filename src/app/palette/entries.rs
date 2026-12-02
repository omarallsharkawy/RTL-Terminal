//! Searchable palette row adapters for LaunchAgent, SSH, ModelPicker, and AgentHistory modes.

use std::path::PathBuf;

use twitty_ai::engine::JournalSummary;
use twitty_core::en;
use twitty_core::language::{fill, UiLanguage};

use crate::render::scene::palette::PaletteItem;

pub(super) struct LaunchAgentEntry {
    pub(super) program: String,
    pub(super) active: bool,
}

impl crate::ui::palette::Searchable for LaunchAgentEntry {
    fn search_fields(&self) -> Vec<&str> {
        vec![self.program.as_str()]
    }
}

pub(super) fn launch_agent_entries_for(
    agent_panel: &crate::ui::agent_panel::AgentPanelState,
) -> Vec<LaunchAgentEntry> {
    let active = agent_panel.active_cli.as_deref();
    agent_panel
        .available_clis
        .iter()
        .map(|program| LaunchAgentEntry {
            active: active == Some(program.as_str()),
            program: program.clone(),
        })
        .collect()
}

pub(super) struct SshPaletteEntry {
    pub(super) destination: String,
    pub(super) title_en: String,
    pub(super) title_ar: String,
    pub(super) tag: Option<String>,
    pub(super) search_extra: String,
}

impl crate::ui::palette::Searchable for SshPaletteEntry {
    fn search_fields(&self) -> Vec<&str> {
        vec![
            self.destination.as_str(),
            self.title_en.as_str(),
            self.search_extra.as_str(),
        ]
    }
}

pub(super) fn ssh_palette_entries_for(
    recent: &[String],
    hosts: &[crate::composer::generators::GeneratedItem],
    query: &str,
    lang: UiLanguage,
) -> Vec<SshPaletteEntry> {
    let mut entries = Vec::new();
    let recent_tag = lang.t("Recent").to_owned();
    let mut seen = std::collections::HashSet::new();

    for dest in recent {
        if seen.insert(dest.clone()) {
            entries.push(SshPaletteEntry {
                destination: dest.clone(),
                title_en: dest.clone(),
                title_ar: dest.clone(),
                tag: Some(recent_tag.clone()),
                search_extra: String::new(),
            });
        }
    }
    for host in hosts {
        if seen.insert(host.value.clone()) {
            entries.push(SshPaletteEntry {
                destination: host.value.clone(),
                title_en: host.value.clone(),
                title_ar: host.value.clone(),
                tag: host.desc.clone(),
                search_extra: host.desc.clone().unwrap_or_default(),
            });
        }
    }
    let trimmed = query.trim();
    if !trimmed.is_empty() && !seen.contains(trimmed) {
        let mut item = PaletteItem::text(en!("Connect to {}"), false);
        item.title_en = fill(&item.title_en, &[&trimmed]);
        item.title_ar = fill(&item.title_ar, &[&trimmed]);
        entries.push(SshPaletteEntry {
            destination: trimmed.to_owned(),
            title_en: item.title_en,
            title_ar: item.title_ar,
            tag: Some("SSH".to_owned()),
            search_extra: trimmed.to_owned(),
        });
    }
    entries
}

pub(super) struct ModelPickerEntry {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) tag: Option<String>,
    pub(super) search_extra: String,
}

impl crate::ui::palette::Searchable for ModelPickerEntry {
    fn search_fields(&self) -> Vec<&str> {
        vec![
            self.id.as_str(),
            self.title.as_str(),
            self.search_extra.as_str(),
        ]
    }
}

pub(super) fn model_picker_entries_for(
    config: &crate::config::TwittyConfig,
    available_clis: &[String],
    cache: &twitty_ai::engine::ModelCatalogCache,
    query: &str,
    lang: UiLanguage,
) -> Vec<ModelPickerEntry> {
    let engine_cfg = crate::ui::settings_ai::engine_config(config, available_clis, |_| true);
    let key = twitty_ai::engine::provider_key_for(&engine_cfg);
    let models = cache.get(&key).map(|c| c.models.as_slice()).unwrap_or(&[]);
    let current_model =
        crate::ui::settings_ai::active_model_override_for(config, available_clis).unwrap_or("");
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for m in models {
        if !seen.insert(m.id.to_ascii_lowercase()) {
            continue;
        }
        let is_active = if m.id.is_empty() {
            current_model.is_empty()
        } else {
            current_model.eq_ignore_ascii_case(&m.id)
        };
        let title = if is_active {
            format!("● {}", m.label)
        } else {
            m.label.clone()
        };
        entries.push(ModelPickerEntry {
            id: m.id.clone(),
            title,
            tag: m.group.clone(),
            search_extra: m.group.clone().unwrap_or_default(),
        });
    }
    let trimmed = query.trim();
    if !trimmed.is_empty() && !seen.contains(&trimmed.to_ascii_lowercase()) {
        let custom_title = fill(lang.t("Use custom model: {}"), &[&trimmed]);
        entries.push(ModelPickerEntry {
            id: trimmed.to_owned(),
            title: custom_title,
            tag: Some(lang.t("Custom").to_owned()),
            search_extra: trimmed.to_owned(),
        });
    }
    entries
}

pub(super) struct AgentHistoryEntry {
    pub(super) path: PathBuf,
    pub(super) title: String,
    pub(super) tag: String,
}

impl crate::ui::palette::Searchable for AgentHistoryEntry {
    fn search_fields(&self) -> Vec<&str> {
        vec![self.title.as_str(), self.tag.as_str()]
    }
}

pub(super) fn agent_history_entries_for(journals: &[JournalSummary]) -> Vec<AgentHistoryEntry> {
    journals
        .iter()
        .map(|j| {
            let title = if j.first_prompt.trim().is_empty() {
                j.path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Session")
                    .to_owned()
            } else {
                j.first_prompt.replace('\n', " ")
            };
            let tag = format!("{} ev", j.record_count);
            AgentHistoryEntry {
                path: j.path.clone(),
                title,
                tag,
            }
        })
        .collect()
}
