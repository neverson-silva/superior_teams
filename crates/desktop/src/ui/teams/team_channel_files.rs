use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::{Theme, ThemeVariant},
};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, Render, SharedString, Window, div, prelude::*, px,
    rgb,
};
use std::rc::Rc;

use super::TeamAction;
use super::team_text_field::TeamTextField;
use crate::domain::teams::{ChannelFile, ChannelFilesPage};

#[derive(Clone, Debug, Default)]
pub struct TeamFileViewModel {
    pub id: String,
    pub web_url: Option<String>,
    pub team_name: String,
    pub channel_name: String,
    pub name: String,
    pub kind: String,
    pub size: String,
    pub modified: String,
    pub parent_path: String,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamFileDialog {
    CreateFolder,
    Rename,
    Remove,
}

pub struct TeamChannelFiles {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub channel_name: String,
    pub team_id: String,
    pub channel_id: String,
    pub drive_id: String,
    pub current_folder_id: String,
    root_folder_id: String,
    folder_stack: Vec<(String, String)>,
    folder_name: String,
    action_handler: Option<Rc<dyn Fn(TeamAction)>>,
    pub notification_level: String,
    pub include_replies: bool,
    notifications_menu_open: bool,
    pub current_path: String,
    /// Original collection index of the selected visible row, matching the QML selectedIndex.
    pub selected_index: Option<usize>,
    pub files: Vec<TeamFileViewModel>,
    pub loading: bool,
    pub issue: Option<String>,
    pub notice: Option<String>,
    pub dialog: Option<TeamFileDialog>,
    pub context_menu_open: bool,
    pub name_input: String,
    name_input_field: Option<Entity<TeamTextField>>,
    dialog_focus: Option<FocusHandle>,
    previous_focus: Option<FocusHandle>,
    dialog_was_open: bool,
}

impl TeamChannelFiles {
    pub(crate) fn modal_dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn dismiss_modal_dialog(&mut self, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            self.name_input.clear();
            if let Some(input) = self.name_input_field.as_ref() {
                input.update(cx, |field, cx| field.set_text(String::new(), cx));
            }
            cx.notify();
        }
    }

    pub fn new(
        theme: Theme,
        locale: Locale,
        team: impl Into<String>,
        channel: impl Into<String>,
    ) -> Self {
        Self {
            theme,
            locale,
            team_name: team.into(),
            channel_name: channel.into(),
            team_id: String::new(),
            channel_id: String::new(),
            drive_id: String::new(),
            current_folder_id: String::new(),
            root_folder_id: String::new(),
            folder_stack: Vec::new(),
            folder_name: String::new(),
            action_handler: None,
            notification_level: "feed".into(),
            include_replies: false,
            notifications_menu_open: false,
            current_path: String::new(),
            selected_index: None,
            files: Vec::new(),
            loading: false,
            issue: None,
            notice: None,
            dialog: None,
            context_menu_open: false,
            name_input: String::new(),
            name_input_field: None,
            dialog_focus: None,
            previous_focus: None,
            dialog_was_open: false,
        }
    }

    /// Change the team/channel projection and reset its local folder navigation.
    pub fn set_context(
        &mut self,
        team_id: impl Into<String>,
        channel_id: impl Into<String>,
        team: impl Into<String>,
        channel: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let team_id = team_id.into();
        let channel_id = channel_id.into();
        let team = team.into();
        let channel = channel.into();
        if self.team_id == team_id
            && self.channel_id == channel_id
            && self.team_name == team
            && self.channel_name == channel
        {
            return;
        }
        self.team_id = team_id;
        self.channel_id = channel_id;
        self.team_name = team;
        self.channel_name = channel;
        self.current_path.clear();
        self.drive_id.clear();
        self.current_folder_id.clear();
        self.root_folder_id.clear();
        self.folder_stack.clear();
        self.folder_name.clear();
        self.files.clear();
        self.selected_index = None;
        self.notifications_menu_open = false;
        cx.notify();
    }

    pub fn set_action_handler(&mut self, handler: impl Fn(TeamAction) + 'static) {
        self.action_handler = Some(Rc::new(handler));
    }

    fn emit(&self, action: TeamAction) {
        if let Some(handler) = &self.action_handler {
            handler(action);
        }
    }

    pub fn set_files(&mut self, files: Vec<TeamFileViewModel>) {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.team_channel_files.set_files");
        self.files = files;
        self.selected_index = None;
    }

    pub fn replace_files(&mut self, files: Vec<TeamFileViewModel>, cx: &mut Context<Self>) {
        self.set_files(files);
        cx.notify();
    }

    pub fn set_page(&mut self, page: ChannelFilesPage, cx: &mut Context<Self>) {
        self.drive_id = page.drive_id;
        if self.current_path.is_empty() {
            self.root_folder_id = page.folder_id.clone();
        }
        self.current_folder_id = page.folder_id;
        self.folder_name = page.folder_name;
        self.notification_level = page
            .notification_settings
            .as_ref()
            .map(|settings| settings.level.clone())
            .unwrap_or_else(|| "unknown".to_owned());
        self.include_replies = page
            .notification_settings
            .is_some_and(|settings| settings.include_replies);
        self.files = page
            .items
            .into_iter()
            .map(|item| self.view_model(item))
            .collect();
        self.loading = false;
        self.issue = None;
        self.selected_index = None;
        cx.notify();
    }

    fn view_model(&self, item: ChannelFile) -> TeamFileViewModel {
        let path = if self.current_path.is_empty() {
            item.name.clone()
        } else {
            format!("{}/{}", self.current_path, item.name)
        };
        TeamFileViewModel {
            id: item.id,
            web_url: item.web_url,
            team_name: self.team_name.clone(),
            channel_name: self.channel_name.clone(),
            name: item.name,
            kind: if item.is_folder { "folder" } else { "file" }.to_owned(),
            size: format_file_size(item.size),
            modified: format_file_modified(item.last_modified_at.as_deref()),
            parent_path: self.current_path.clone(),
            path,
        }
    }

    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    pub fn set_issue(&mut self, issue: Option<String>) {
        self.issue = issue;
    }

    pub fn set_theme_locale(&mut self, theme: Theme, locale: Locale) {
        self.theme = theme;
        self.locale = locale;
    }

    pub fn set_current_path(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        self.current_path = path.into();
        self.selected_index = None;
        self.context_menu_open = false;
        cx.notify();
    }

    pub fn current_files(&self) -> Vec<&TeamFileViewModel> {
        self.files
            .iter()
            .filter(|file| {
                file.team_name == self.team_name
                    && file.channel_name == self.channel_name
                    && file.parent_path == self.current_path
            })
            .collect()
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let (folder_id, path) = self
            .folder_stack
            .pop()
            .unwrap_or_else(|| (self.root_folder_id.clone(), String::new()));
        self.current_folder_id = folder_id.clone();
        self.current_path = path;
        self.selected_index = None;
        self.context_menu_open = false;
        self.emit(TeamAction::LoadChannelFiles {
            team_id: self.team_id.clone(),
            channel_id: self.channel_id.clone(),
            folder_id: Some(folder_id),
            request_id: uuid::Uuid::new_v4().to_string(),
        });
        cx.notify();
    }

    fn visible_indices(&self) -> Vec<usize> {
        self.files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| {
                (file.team_name == self.team_name
                    && file.channel_name == self.channel_name
                    && file.parent_path == self.current_path)
                    .then_some(index)
            })
            .collect()
    }

    fn selected_item_index(&self) -> Option<usize> {
        self.selected_index
            .filter(|selected| self.visible_indices().contains(selected))
    }

    fn open_dialog(&mut self, dialog: TeamFileDialog, cx: &mut Context<Self>) {
        self.dialog = Some(dialog);
        self.name_input = if dialog == TeamFileDialog::Rename {
            self.selected_item_index()
                .and_then(|index| self.files.get(index))
                .map_or_else(String::new, |file| file.name.clone())
        } else {
            String::new()
        };
        self.context_menu_open = false;
        cx.notify();
    }

    fn submit_dialog(&mut self, cx: &mut Context<Self>) {
        let _profile =
            crate::dev_profiling::profile_scope("ui.teams.team_channel_files.submit_dialog");
        let input = self.name_input.clone();
        let request_id = uuid::Uuid::new_v4().to_string();
        match self.dialog {
            Some(TeamFileDialog::CreateFolder) if !input.trim().is_empty() => {
                self.emit(TeamAction::CreateChannelFileFolder {
                    team_id: self.team_id.clone(),
                    channel_id: self.channel_id.clone(),
                    drive_id: self.drive_id.clone(),
                    parent_folder_id: self.current_folder_id.clone(),
                    name: input.trim().to_owned(),
                    request_id,
                });
            }
            Some(TeamFileDialog::Rename) if !input.trim().is_empty() => {
                let Some(item) = self
                    .selected_item_index()
                    .and_then(|index| self.files.get(index))
                else {
                    return;
                };
                self.emit(TeamAction::RenameChannelFile {
                    team_id: self.team_id.clone(),
                    channel_id: self.channel_id.clone(),
                    drive_id: self.drive_id.clone(),
                    parent_folder_id: self.current_folder_id.clone(),
                    item_id: item.id.clone(),
                    name: input.trim().to_owned(),
                    request_id,
                });
            }
            Some(TeamFileDialog::Remove) => {
                let Some(item) = self
                    .selected_item_index()
                    .and_then(|index| self.files.get(index))
                else {
                    return;
                };
                self.emit(TeamAction::DeleteChannelFile {
                    team_id: self.team_id.clone(),
                    channel_id: self.channel_id.clone(),
                    drive_id: self.drive_id.clone(),
                    parent_folder_id: self.current_folder_id.clone(),
                    item_id: item.id.clone(),
                    request_id,
                });
            }
            Some(_) => {}
            None => return,
        }
        self.dialog = None;
        self.name_input.clear();
        self.loading = true;
        self.notice = None;
        cx.notify();
    }
}

fn file_icon_tone(theme: Theme) -> &'static str {
    if theme.variant == ThemeVariant::HighContrast {
        "brand"
    } else if theme.is_dark {
        "muted"
    } else {
        "light"
    }
}

fn format_file_size(size: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let size = size as f64;
    if size >= GB {
        format!("{:.1} GB", size / GB)
    } else if size >= MB {
        format!("{:.1} MB", size / MB)
    } else if size >= KB {
        format!("{:.0} KB", size / KB)
    } else if size == 1.0 {
        "1 byte".to_owned()
    } else {
        format!("{size:.0} bytes")
    }
}

fn format_file_modified(value: Option<&str>) -> String {
    value
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|date| date.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}

pub(super) fn render_preview(
    theme: Theme,
    locale: Locale,
    path: &str,
    files: &[TeamFileViewModel],
) -> impl IntoElement {
    let heading = if path.is_empty() {
        tr(locale, "channel-files.section", "Arquivos do canal").to_string()
    } else {
        path.to_owned()
    };
    let icon_tone = file_icon_tone(theme);
    let visible = files.iter().filter(|file| file.parent_path == path);
    let rows = visible.enumerate().map(|(index, file)| {
        let folder = file.kind == "folder";
        div()
            .id(SharedString::from(format!(
                "team-file-{}-{index}",
                file.name
            )))
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(39.))
            .px(px(8.))
            .rounded(px(4.))
            .bg(theme.color("transparent"))
            .hover(|s| s.bg(gpui::rgba((theme.surface << 8) | 204)))
            .child(fluent_icon(
                if folder {
                    "FolderRegular"
                } else {
                    "DocumentRegular"
                },
                icon_tone,
                16.0,
            ))
            .child(div().flex_1().text_size(px(10.)).child(file.name.clone()))
            .child(
                div()
                    .w(px(115.))
                    .text_size(px(8.))
                    .text_color(rgb(theme.muted))
                    .child(file.modified.clone()),
            )
            .child(
                div()
                    .w(px(68.))
                    .text_size(px(8.))
                    .text_color(rgb(theme.muted))
                    .child(file.size.clone()),
            )
    });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .bg(rgb(theme.surface))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(12.))
                .h(px(46.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .when(!path.is_empty(), |header| {
                    header.child(fluent_icon("ChevronLeftRegular", icon_tone, 16.0))
                })
                .child(
                    div()
                        .flex_1()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(heading),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(fluent_icon("FolderAddRegular", icon_tone, 16.0))
                        .child(fluent_icon("ArrowUploadRegular", icon_tone, 16.0)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(14.))
                .text_size(px(9.))
                .text_color(rgb(theme.muted))
                .child(tr(locale, "channel-files.folder", "Nome"))
                .child(div().flex_1())
                .child(tr(
                    locale,
                    "channel-files.modifiedAndSize",
                    "Modificado        Tamanho",
                )),
        )
        .child(
            div()
                .id("channel-files-preview")
                .flex()
                .flex_col()
                .flex_1()
                .px(px(8.))
                .overflow_y_scroll()
                .children(rows)
                .when(files.is_empty(), |el| {
                    el.child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(theme.muted))
                            .child(tr(
                                locale,
                                "channel-files.empty",
                                "Esta pasta ainda não tem arquivos.",
                            )),
                    )
                }),
        )
        .child(
            div()
                .px(px(12.))
                .py(px(7.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .text_size(px(8.))
                .text_color(rgb(theme.muted))
                .child(tr(
                    locale,
                    "channel-files.localStorageNotice",
                    "Arquivos de demonstração locais · nenhuma integração com armazenamento",
                )),
        )
}

impl Render for TeamChannelFiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _profile = crate::dev_profiling::profile_scope("ui.teams.channel_files");
        if self.dialog.is_none() && self.dialog_was_open {
            if let (Some(focus), Some(previous)) = (&self.dialog_focus, self.previous_focus.take())
            {
                if focus.contains_focused(window, cx) {
                    window.focus(&previous, cx);
                }
            }
            self.dialog_was_open = false;
        }
        let t = self.theme;
        let l = self.locale;
        let weak_self = cx.entity().downgrade();
        if self.name_input_field.is_none() {
            let change_weak = weak_self.clone();
            let submit_weak = weak_self.clone();
            let cancel_weak = weak_self.clone();
            let initial = self.name_input.clone();
            self.name_input_field = Some(cx.new(|field_cx| {
                TeamTextField::new(
                    field_cx,
                    t,
                    l,
                    "channel-files.folderName",
                    "Nome da pasta",
                    initial,
                    Some(80),
                    36.,
                    rgb(t.surface2),
                    t.line,
                    true,
                    move |text, app| {
                        if let Some(view) = change_weak.upgrade() {
                            let _ = view.update(app, |this, cx| {
                                this.name_input = text;
                                cx.notify();
                            });
                        }
                    },
                )
                .with_id("team-file-name-input")
                .with_submit_handler(move |app| {
                    if let Some(view) = submit_weak.upgrade() {
                        let _ = view.update(app, |this, cx| this.submit_dialog(cx));
                    }
                })
                .with_cancel_handler(move |app| {
                    if let Some(view) = cancel_weak.upgrade() {
                        let _ = view.update(app, |this, cx| {
                            this.dialog = None;
                            this.name_input.clear();
                            cx.notify();
                        });
                    }
                })
            }));
        }
        let name_input_field = self.name_input_field.as_ref().unwrap().clone();
        let name_input = self.name_input.clone();
        let name_limit = if self.dialog == Some(TeamFileDialog::Rename) {
            120
        } else {
            80
        };
        let (name_placeholder_key, name_placeholder) =
            if self.dialog == Some(TeamFileDialog::Rename) {
                ("channel-files.newName", "Novo nome")
            } else {
                ("channel-files.folderName", "Nome da pasta")
            };
        let name_placeholder = tr(l, name_placeholder_key, name_placeholder).to_string();
        let name_input_enabled = matches!(
            self.dialog,
            Some(TeamFileDialog::CreateFolder | TeamFileDialog::Rename)
        );
        name_input_field.update(cx, |field, field_cx| {
            field.set_theme_locale(t, l, field_cx);
            field.set_colors(rgb(t.surface2), t.line, field_cx);
            field.set_text(name_input, field_cx);
            field.configure(
                name_input_enabled,
                Some(name_limit),
                Some(name_placeholder),
                field_cx,
            );
        });
        let dialog_focus = self.dialog.map(|kind| {
            let focus = self
                .dialog_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if !self.dialog_was_open {
                self.previous_focus = window.focused(cx);
                if matches!(kind, TeamFileDialog::CreateFolder | TeamFileDialog::Rename) {
                    window.focus(&name_input_field.read(cx).focus_handle(), cx);
                } else {
                    window.focus(&focus, cx);
                }
                self.dialog_was_open = true;
            }
            focus
        });
        let icon_tone = file_icon_tone(t);
        let indices = self.visible_indices();
        let rows = indices.iter().map(|index| {
            let index = *index;
            let file = self.files[index].clone();
            let name = file.name.clone();
            let path = file.path.clone();
            let item_id = file.id.clone();
            let web_url = file.web_url.clone();
            let modified = file.modified.clone();
            let size = file.size.clone();
            let is_folder = file.kind == "folder";
            let selected = self.selected_index == Some(index);
            div()
                .id(SharedString::from(format!(
                    "team-file-row-{}-{}-{}",
                    file.parent_path, file.name, index
                )))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(40.))
                .px(px(9.))
                .rounded(px(4.))
                .bg(if selected {
                    gpui::rgba((t.brand_bright << 8) | 31)
                } else {
                    t.color("transparent")
                })
                .hover(|style| style.bg(gpui::rgba((t.surface2 << 8) | 204)))
                .child(fluent_icon(
                    if is_folder {
                        "FolderRegular"
                    } else {
                        "DocumentRegular"
                    },
                    icon_tone,
                    16.0,
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("team-file-name-{index}")))
                        .flex_1()
                        .text_size(px(10.))
                        .child(name.clone())
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_folder {
                                this.folder_stack.push((
                                    this.current_folder_id.clone(),
                                    this.current_path.clone(),
                                ));
                                this.current_folder_id = item_id.clone();
                                this.current_path = path.clone();
                                this.selected_index = None;
                                this.loading = true;
                                this.emit(TeamAction::LoadChannelFiles {
                                    team_id: this.team_id.clone(),
                                    channel_id: this.channel_id.clone(),
                                    folder_id: Some(item_id.clone()),
                                    request_id: uuid::Uuid::new_v4().to_string(),
                                });
                            } else if let Some(web_url) = web_url.clone() {
                                this.emit(TeamAction::OpenChannelFile { web_url });
                            } else {
                                this.selected_index = Some(index);
                            }
                            this.context_menu_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .w(px(115.))
                        .text_size(px(8.))
                        .text_color(rgb(t.muted))
                        .child(modified),
                )
                .child(
                    div()
                        .w(px(68.))
                        .text_size(px(8.))
                        .text_color(rgb(t.muted))
                        .child(size),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("team-file-menu-{}", index)))
                        .px(px(5.))
                        .text_color(rgb(t.muted))
                        .child("⋯")
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_index = Some(index);
                            this.context_menu_open = true;
                            cx.notify();
                        })),
                )
        });
        let list = div()
            .id("team-files-list")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .children(rows)
            .when(self.loading, |element| {
                element.child(
                    div()
                        .p(px(12.))
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(tr(l, "channel-files.loading", "Carregando arquivos…")),
                )
            })
            .when(self.issue.is_some(), |element| {
                element.child(
                    div()
                        .p(px(12.))
                        .text_size(px(10.))
                        .text_color(rgb(t.danger))
                        .child(self.issue.clone().unwrap_or_default()),
                )
            })
            .when(
                !self.loading && self.issue.is_none() && indices.is_empty(),
                |element| {
                    element.child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.))
                            .text_color(rgb(t.muted))
                            .child(tr(
                                l,
                                "channel-files.empty",
                                "Esta pasta ainda não tem arquivos.",
                            )),
                    )
                },
            );
        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .h(px(48.))
            .border_b_1()
            .border_color(rgb(t.line))
            .when(!self.current_path.is_empty(), |element| {
                element.child(
                    div()
                        .id("team-files-back")
                        .px(px(7.))
                        .text_size(px(10.))
                        .text_color(rgb(t.brand_bright))
                        .cursor_pointer()
                        .child(fluent_icon("ChevronLeftRegular", icon_tone, 16.0))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    t,
                                    tr(l, "channel-files.back", "Voltar para a pasta anterior"),
                                )
                            })
                            .into()
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::BOLD)
                    .truncate()
                    .child(if self.current_path.is_empty() {
                        tr(l, "channel-files.section", "Arquivos do canal")
                    } else {
                        self.current_path.clone().into()
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .id("team-files-notifications")
                            .px(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(t.brand_bright))
                            .cursor_pointer()
                            .child(fluent_icon("AlertRegular", icon_tone, 16.0))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        t,
                                        tr(
                                            l,
                                            "channel-files.notifications",
                                            "Notificações do canal",
                                        ),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.notifications_menu_open = !this.notifications_menu_open;
                                this.context_menu_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("team-files-upload")
                            .px(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(t.brand_bright))
                            .cursor_pointer()
                            .child(fluent_icon("ArrowUploadRegular", icon_tone, 16.0))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        t,
                                        tr(
                                            l,
                                            "channel-files.selectUpload",
                                            "Selecionar arquivo para enviar ao canal",
                                        ),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.emit(TeamAction::UploadChannelFile {
                                    team_id: this.team_id.clone(),
                                    channel_id: this.channel_id.clone(),
                                    drive_id: this.drive_id.clone(),
                                    parent_folder_id: this.current_folder_id.clone(),
                                    request_id: uuid::Uuid::new_v4().to_string(),
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("team-files-create-folder")
                            .px(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(t.brand_bright))
                            .cursor_pointer()
                            .child(fluent_icon("FolderAddRegular", icon_tone, 16.0))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        t,
                                        tr(
                                            l,
                                            "channel-files.createFolder",
                                            "Criar pasta neste canal",
                                        ),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_dialog(TeamFileDialog::CreateFolder, cx);
                            })),
                    ),
            );
        let selected_row_position = self
            .selected_item_index()
            .and_then(|selected| indices.iter().position(|index| *index == selected));
        let menu = (self.context_menu_open && selected_row_position.is_some()).then(|| {
            let top = 78. + selected_row_position.unwrap_or_default() as f32 * 40.;
            div()
                .absolute()
                .top(px(top))
                .right(px(8.))
                .w(px(210.))
                .flex()
                .flex_col()
                .p(px(5.))
                .gap(px(2.))
                .rounded(px(6.))
                .bg(t.color("chatList"))
                .border_1()
                .border_color(rgb(t.line))
                .child(
                    div()
                        .id("team-file-rename")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(4.))
                        .text_size(px(9.))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .child(tr(l, "channel-files.rename", "Renomear"))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_dialog(TeamFileDialog::Rename, cx);
                        })),
                )
                .child(
                    div()
                        .id("team-file-remove")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(4.))
                        .text_size(px(9.))
                        .text_color(rgb(t.danger))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .child(tr(l, "channel-files.moveToTrash", "Mover para a lixeira"))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_dialog(TeamFileDialog::Remove, cx);
                        })),
                )
        });
        let notifications_menu = self.notifications_menu_open.then(|| {
            let choices = [
                ("bannerAndFeed", "Faixas e feed"),
                ("feed", "Somente feed"),
                ("off", "Desativadas"),
            ];
            let rows = choices.into_iter().map(|(level, label)| {
                let selected = self.notification_level == level;
                let level = level.to_owned();
                div()
                    .id(SharedString::from(format!("channel-notifications-{level}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .px(px(9.))
                    .py(px(7.))
                    .rounded(px(4.))
                    .text_size(px(9.))
                    .hover(|style| style.bg(rgb(t.surface2)))
                    .child(fluent_icon(
                        if selected {
                            "RadioButtonSelectedRegular"
                        } else {
                            "RadioButtonRegular"
                        },
                        icon_tone,
                        15.0,
                    ))
                    .child(label)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.notifications_menu_open = false;
                        this.emit(TeamAction::SetChannelNotifications {
                            team_id: this.team_id.clone(),
                            channel_id: this.channel_id.clone(),
                            folder_id: Some(this.current_folder_id.clone()),
                            level: level.clone(),
                            include_replies: this.include_replies,
                            request_id: uuid::Uuid::new_v4().to_string(),
                        });
                        cx.notify();
                    }))
            });
            div()
                .absolute()
                .top(px(52.))
                .right(px(90.))
                .w(px(218.))
                .flex()
                .flex_col()
                .p(px(6.))
                .rounded(px(6.))
                .bg(t.color("chatList"))
                .border_1()
                .border_color(rgb(t.line))
                .shadow(crate::ui::shared::floating_surface_shadow())
                .child(
                    div()
                        .px(px(9.))
                        .py(px(6.))
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(
                            self.locale,
                            "channel-files.notifications",
                            "Notificações do canal",
                        )),
                )
                .children(rows)
                .child(
                    div()
                        .id("channel-notifications-include-replies")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(4.))
                        .text_size(px(9.))
                        .hover(|style| style.bg(rgb(t.surface2)))
                        .child(fluent_icon(
                            if self.include_replies {
                                "CheckboxCheckedRegular"
                            } else {
                                "CheckboxUncheckedRegular"
                            },
                            icon_tone,
                            15.0,
                        ))
                        .child(tr(
                            self.locale,
                            "channel-files.includeReplies",
                            "Incluir respostas",
                        ))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            let include_replies = !this.include_replies;
                            this.notifications_menu_open = false;
                            this.emit(TeamAction::SetChannelNotifications {
                                team_id: this.team_id.clone(),
                                channel_id: this.channel_id.clone(),
                                folder_id: Some(this.current_folder_id.clone()),
                                level: this.notification_level.clone(),
                                include_replies,
                                request_id: uuid::Uuid::new_v4().to_string(),
                            });
                            cx.notify();
                        })),
                )
        });
        let dialog = match self.dialog {
            Some(TeamFileDialog::CreateFolder) => Some((
                tr(l, "channel-files.newFolder", "Nova pasta"),
                tr(l, "channel-files.folderName", "Nome da pasta"),
                tr(l, "common.save", "Criar"),
            )),
            Some(TeamFileDialog::Rename) => Some((
                tr(l, "channel-files.rename", "Renomear item"),
                tr(l, "channel-files.newName", "Novo nome"),
                tr(l, "common.save", "Salvar"),
            )),
            Some(TeamFileDialog::Remove) => None,
            None => None,
        };
        let remove_dialog = self.dialog == Some(TeamFileDialog::Remove);
        let overlay = self.dialog.map(|kind| {
            let title = match kind {
                TeamFileDialog::CreateFolder => tr(l, "channel-files.newFolder", "Nova pasta"),
                TeamFileDialog::Rename => tr(l, "channel-files.rename", "Renomear item"),
                TeamFileDialog::Remove => tr(
                    l,
                    "channel-files.confirmRemove",
                    "Confirmar remoção do item",
                ),
            };
            let body = if kind == TeamFileDialog::Remove {
                let name = self
                    .selected_item_index()
                    .and_then(|index| self.files.get(index))
                    .map_or_else(String::new, |file| file.name.clone());
                format!(
                    "{}\n{}",
                    tr(
                        l,
                        "channel-files.moveToTrashQuestion",
                        "Mover “{name}” para a lixeira?"
                    )
                    .to_string()
                    .replace("{name}", &name),
                    tr(
                        l,
                        "channel-files.trashDetails",
                        "O item poderá ser restaurado."
                    ),
                )
            } else {
                String::new()
            };
            let mut panel = div()
                .flex()
                .flex_col()
                .w(px(380.))
                .gap(px(12.))
                .p(px(18.))
                .rounded(px(crate::ui::shared::MODAL_RADIUS))
                .border_1()
                .border_color(rgb(crate::ui::shared::modal_border_color(t)))
                .bg(crate::ui::shared::modal_surface_color(t))
                .shadow(crate::ui::shared::modal_shadow(t))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                );
            if kind == TeamFileDialog::Remove {
                panel = panel.child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(t.muted))
                        .child(body),
                );
            } else if dialog.is_some() {
                panel = panel.child(div().w(px(300.)).child(name_input_field.clone()));
            }
            panel
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(7.))
                        .child(
                            div()
                                .id("team-file-dialog-cancel")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(t.surface2))
                                .text_size(px(9.))
                                .child(tr(l, "common.cancel", "Cancelar"))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dialog = None;
                                    this.name_input.clear();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("team-file-dialog-confirm")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(if remove_dialog { t.danger } else { t.brand }))
                                .text_size(px(9.))
                                .text_color(rgb(t.color_rgb("textOnAccent")))
                                .child(if remove_dialog {
                                    tr(l, "common.yes", "Sim")
                                } else if let Some((_, _, label)) = dialog.as_ref() {
                                    label.clone()
                                } else {
                                    tr(l, "common.save", "Salvar")
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_dialog(cx);
                                })),
                        ),
                )
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .relative()
            .bg(rgb(t.surface))
            .child(header)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(32.))
                    .px(px(15.))
                    .text_size(px(9.))
                    .text_color(rgb(t.muted))
                    .child(tr(l, "channel-files.folder", "Nome"))
                    .child(div().flex_1())
                    .child(tr(l, "channel-files.modified", "Modificado"))
                    .child(div().w(px(68.)).text_color(rgb(t.muted)).child(tr(
                        l,
                        "channel-files.size",
                        "Tamanho",
                    ))),
            )
            .child(list)
            .when(menu.is_some(), |element| {
                element.child(menu.unwrap_or_else(div))
            })
            .when(notifications_menu.is_some(), |element| {
                element.child(notifications_menu.unwrap_or_else(div))
            })
            .when(self.notice.is_some(), |element| {
                element.child(
                    div()
                        .h(px(28.))
                        .px(px(14.))
                        .text_size(px(9.))
                        .text_color(rgb(t.muted))
                        .child(self.notice.clone().unwrap_or_default()),
                )
            })
            .child(
                div()
                    .h(px(28.))
                    .px(px(14.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .flex()
                    .items_center()
                    .text_size(px(8.))
                    .text_color(rgb(t.muted))
                    .child(tr(
                        l,
                        "channel-files.sharepointNotice",
                        "Arquivos armazenados na biblioteca SharePoint deste canal.",
                    )),
            )
            .when(overlay.is_some(), |element| {
                let focus = dialog_focus.clone();
                element.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(crate::ui::shared::modal_backdrop_color(self.theme))
                        .when_some(focus, |overlay, focus| {
                            overlay.track_focus(&focus).on_key_down(cx.listener(
                                |this, event: &KeyDownEvent, _, cx| {
                                    if event.keystroke.key == "escape" {
                                        this.dialog = None;
                                        this.name_input.clear();
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                },
                            ))
                        })
                        .child(overlay.unwrap_or_else(|| div().into_any_element())),
                )
            })
    }
}
