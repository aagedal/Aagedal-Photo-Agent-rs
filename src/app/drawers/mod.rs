use super::*;

mod variables;
mod templates;
mod keywords;
mod rename;
mod export;
mod ingest;
mod upload;
mod metadata_tools;
mod trash;
mod teams;
mod media_tools;

impl PhotoApp {
    // -------------------------------------------------------------------------
    // Floating Drawers: Variables `{}` & Metadata Templates
    // -------------------------------------------------------------------------

    pub(super) fn refresh_rename_plan(&mut self) {
        let indices = self.selected_indices_in_display_order();
        self.cached_rename_plan = build_rename_plan(
            &self.photos,
            &indices,
            &self.metadata_map,
            &self.technical_map,
            &self.custom_vars,
            &self.rename_recipe,
        );
        self.rename_plan_dirty = false;
    }

    #[allow(dead_code)]
    pub(super) fn load_template_for_editing(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(tpl) = self.templates.get(idx).cloned() else {
            return;
        };
        let meta = PhotoMetadata {
            headline: tpl.headline,
            description: tpl.description,
            keywords: tpl.keywords,
            person_shown: tpl.person_shown,
            creators: tpl.creators,
            copyright: tpl.copyright,
            rights_usage_terms: tpl.rights_usage_terms,
            credit: tpl.credit,
            source: tpl.source,
            event: tpl.event,
            instructions: tpl.instructions,
            job_id: tpl.job_id,
            caption_writer: tpl.caption_writer,
            creator_job_title: tpl.creator_job_title,
            location_created: tpl.location_created,
            location_shown: tpl.location_shown,
            contact: tpl.contact,
            digital_source_type: tpl.digital_source_type,
            rating: tpl.rating.unwrap_or(0),
            color_label: tpl.color_label.unwrap_or(ColorLabel::None),
            ..Default::default()
        };
        self.form.load_from(&meta);
        self.editing_template_index = Some(idx);
        self.new_template_name.set_value(&tpl.name);
        self.status_message = format!(
            "Editing template '{}' in Metadata panel — click Save to update",
            tpl.name
        );
        cx.notify();
    }

    pub(super) fn export_templates_dialog(&mut self, cx: &mut Context<Self>) {
        let templates = self.templates.clone();
        let custom_vars = self.custom_vars.clone();
        let dir = self
            .current_dir
            .clone()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(&dir, Some("AagedalTemplates.json"));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = receiver.await {
                let res = export_templates_to_path(&path, &templates, &custom_vars);
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok(()) => {
                            app.status_message = format!(
                                "Exported {} template(s) to {}",
                                templates.len(),
                                path_file_name(&path)
                            );
                        }
                        Err(e) => app.status_message = format!("Export templates failed: {e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn import_templates_dialog(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import Metadata Templates JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await
                && let Some(path) = paths.into_iter().next()
            {
                let res = import_templates_from_path(&path);
                let _ = this.update(cx, |app, cx| {
                    match res {
                        Ok((imported, vars_opt)) => {
                            let count = imported.len();
                            for tpl in imported {
                                if let Some(existing) = app
                                    .templates
                                    .iter_mut()
                                    .find(|t| t.id == tpl.id || t.name.eq_ignore_ascii_case(&tpl.name))
                                {
                                    *existing = tpl;
                                } else {
                                    app.templates.push(tpl);
                                }
                            }
                            save_templates(&app.templates);
                            if let Some(vars) = vars_opt {
                                for (k, v) in vars {
                                    app.custom_vars.entry(k).or_insert(v);
                                }
                                save_custom_variables(&app.custom_vars);
                            }
                            app.status_message = format!("Imported {count} metadata template(s)");
                        }
                        Err(e) => app.status_message = format!("Import templates failed: {e}"),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }


    pub(super) fn render_drawer(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        match self.active_drawer {
            ActiveDrawer::None => None,
            ActiveDrawer::Variables => Some(self.render_drawer_variables(cx)),
            ActiveDrawer::Templates => Some(self.render_drawer_templates(cx)),
            ActiveDrawer::Keywords => Some(self.render_drawer_keywords(cx)),
            ActiveDrawer::Rename => Some(self.render_drawer_rename(cx)),
            ActiveDrawer::Export => Some(self.render_drawer_export(cx)),
            ActiveDrawer::Ingest => Some(self.render_drawer_ingest(cx)),
            ActiveDrawer::Upload => Some(self.render_drawer_upload(cx)),
            ActiveDrawer::MetadataTools => Some(self.render_drawer_metadata_tools(cx)),
            ActiveDrawer::Trash => Some(self.render_drawer_trash(cx)),
            ActiveDrawer::Teams => Some(self.render_drawer_teams(cx)),
        }
    }
}
