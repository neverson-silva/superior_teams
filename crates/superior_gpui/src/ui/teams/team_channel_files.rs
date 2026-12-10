use crate::ui::{
    assets::fluent_icon,
    i18n::{Locale, tr},
    shared::StyledToolTip,
    theme::{Theme, ThemeVariant},
};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Render, SharedString, Window, div,
    prelude::*, px, rgb,
};
use std::rc::Rc;

use super::team_text_field::TeamTextField;

#[derive(Clone, Debug, Default)]
pub struct TeamFileViewModel {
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

/// Parent-view events exposed by the inline preview builder. The host owns the
/// corresponding projection and can keep the demo mutations in `TeamsView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamFileIntent {
    NavigateBack,
    CreateFolderRequested,
    AddSampleFile,
    OpenFolder(String),
    SelectFile(usize),
    OpenItemMenu(usize),
    RenameSelected,
    RemoveSelected,
    SetNameInput(String),
    SubmitDialog,
    CancelDialog,
}

pub(super) struct TeamFilesPreviewState<'a> {
    pub selected_index: Option<usize>,
    pub context_menu_open: bool,
    pub dialog: Option<TeamFileDialog>,
    pub name_input: &'a str,
    pub notice: Option<&'a str>,
    pub loading: bool,
    pub issue: Option<&'a str>,
    pub input_focus: Option<FocusHandle>,
}

pub struct TeamChannelFiles {
    pub theme: Theme,
    pub locale: Locale,
    pub team_name: String,
    pub channel_name: String,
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
            current_path: String::new(),
            selected_index: None,
            files: demo_files(),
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
        team: impl Into<String>,
        channel: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let team = team.into();
        let channel = channel.into();
        if self.team_name == team && self.channel_name == channel {
            return;
        }
        self.team_name = team;
        self.channel_name = channel;
        self.current_path.clear();
        self.selected_index = None;
        cx.notify();
    }

    pub fn set_files(&mut self, files: Vec<TeamFileViewModel>) {
        self.files = files;
        self.selected_index = None;
    }

    pub fn replace_files(&mut self, files: Vec<TeamFileViewModel>, cx: &mut Context<Self>) {
        self.set_files(files);
        cx.notify();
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

    pub fn create_folder(&mut self, name: &str) -> bool {
        let clean = name.trim();
        if clean.is_empty() {
            return false;
        }
        if self.files.iter().any(|file| {
            file.team_name == self.team_name
                && file.channel_name == self.channel_name
                && file.parent_path == self.current_path
                && file.name.to_lowercase() == clean.to_lowercase()
        }) {
            self.notice = Some("Já existe um item com esse nome.".into());
            return false;
        }

        let path = if self.current_path.is_empty() {
            clean.to_owned()
        } else {
            format!("{}/{}", self.current_path, clean)
        };
        self.files.push(TeamFileViewModel {
            team_name: self.team_name.clone(),
            channel_name: self.channel_name.clone(),
            name: clean.to_owned(),
            kind: "folder".into(),
            size: "—".into(),
            modified: "Agora".into(),
            parent_path: self.current_path.clone(),
            path,
        });
        self.notice = Some("Pasta criada nesta demonstração local.".into());
        true
    }

    pub fn add_sample_file(&mut self) -> TeamFileViewModel {
        const EXAMPLES: [&str; 4] = [
            "notas-da-reuniao.docx",
            "proposta-de-arquitetura.pdf",
            "planejamento-sprint.xlsx",
            "captura-de-tela.png",
        ];
        let choice = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos() as usize % EXAMPLES.len())
            .unwrap_or(0);
        let file = TeamFileViewModel {
            team_name: self.team_name.clone(),
            channel_name: self.channel_name.clone(),
            name: EXAMPLES[choice].into(),
            kind: "file".into(),
            size: "1,2 MB".into(),
            modified: "Agora".into(),
            parent_path: self.current_path.clone(),
            path: String::new(),
        };
        self.files.push(file.clone());
        self.notice =
            Some("Arquivo de exemplo adicionado. Nenhum arquivo externo foi enviado.".into());
        file
    }

    pub fn rename_selected(&mut self, name: &str) -> bool {
        let clean = name.trim();
        let Some(index) = self.selected_item_index() else {
            return false;
        };
        if clean.is_empty() {
            return false;
        }
        self.files[index].name = clean.to_owned();
        self.selected_index = None;
        self.notice = Some("Item renomeado nesta demonstração local.".into());
        self.context_menu_open = false;
        true
    }

    pub fn remove_selected(&mut self) -> Option<TeamFileViewModel> {
        let index = self.selected_item_index()?;
        let removed = self.files.remove(index);
        self.selected_index = None;
        self.context_menu_open = false;
        self.notice = Some("Item removido desta demonstração local.".into());
        Some(removed)
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        self.current_path = self
            .current_path
            .rsplit_once('/')
            .map(|(parent, _)| parent.to_owned())
            .unwrap_or_default();
        self.selected_index = None;
        self.context_menu_open = false;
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
        let input = self.name_input.clone();
        match self.dialog {
            Some(TeamFileDialog::CreateFolder) => {
                self.create_folder(&input);
            }
            Some(TeamFileDialog::Rename) => {
                self.rename_selected(&input);
            }
            Some(TeamFileDialog::Remove) => {
                self.remove_selected();
            }
            None => return,
        }
        self.dialog = None;
        self.name_input.clear();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.dialog = None;
            self.name_input.clear();
        } else if event.keystroke.key == "backspace" {
            self.name_input.pop();
        } else if event.keystroke.key == "enter" || event.keystroke.key == "return" {
            self.submit_dialog(cx);
            return;
        } else if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.platform
            && let Some(character) = event.keystroke.key_char.as_ref()
            && self.name_input.chars().count()
                < if self.dialog == Some(TeamFileDialog::CreateFolder) {
                    80
                } else {
                    120
                }
        {
            self.name_input.push_str(character);
        }
        cx.notify();
    }
}

fn demo_files() -> Vec<TeamFileViewModel> {
    [
        ("Documentos", "folder", "—", "06/11/2026", "", "Documentos"),
        (
            "Proposta de arquitetura.pdf",
            "file",
            "842 KB",
            "Hoje, 14:16",
            "",
            "",
        ),
        (
            "sprint-42-planejamento.xlsx",
            "file",
            "124 KB",
            "Ontem, 16:02",
            "",
            "",
        ),
        (
            "Documentação de API.docx",
            "file",
            "218 KB",
            "Ontem, 11:42",
            "Documentos",
            "",
        ),
        (
            "Diagramas",
            "folder",
            "—",
            "05/11/2026",
            "Documentos",
            "Documentos/Diagramas",
        ),
        (
            "arquitetura-atual.png",
            "file",
            "1,8 MB",
            "05/11/2026",
            "Documentos/Diagramas",
            "",
        ),
    ]
    .into_iter()
    .map(
        |(name, kind, size, modified, parent_path, path)| TeamFileViewModel {
            team_name: "Devs Sem Líderes".into(),
            channel_name: "Geral".into(),
            name: name.into(),
            kind: kind.into(),
            size: size.into(),
            modified: modified.into(),
            parent_path: parent_path.into(),
            path: path.into(),
        },
    )
    .collect()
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
            .bg(gpui::rgba(0x00000000))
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
                .child("Modificado        Tamanho"),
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

pub(super) fn render_preview_with_actions<T: 'static>(
    theme: Theme,
    locale: Locale,
    team_name: &str,
    channel_name: &str,
    path: &str,
    files: &[TeamFileViewModel],
    state: TeamFilesPreviewState<'_>,
    cx: &Context<T>,
    on_action: impl Fn(&mut T, TeamFileIntent, &mut Context<T>) + 'static,
) -> impl IntoElement {
    let on_action: Rc<dyn Fn(&mut T, TeamFileIntent, &mut Context<T>)> = Rc::new(on_action);
    let visible = files
        .iter()
        .enumerate()
        .filter(|(_, file)| {
            file.team_name == team_name
                && file.channel_name == channel_name
                && file.parent_path == path
        })
        .collect::<Vec<_>>();
    let is_empty = visible.is_empty();
    let icon_tone = file_icon_tone(theme);
    let rows = visible.iter().map(|(index, file)| {
        let index = *index;
        let folder = file.kind == "folder";
        let name = file.name.clone();
        let action = if folder {
            TeamFileIntent::OpenFolder(file.path.clone())
        } else {
            TeamFileIntent::SelectFile(index)
        };
        let menu_action = TeamFileIntent::OpenItemMenu(index);
        div()
            .id(SharedString::from(format!(
                "team-file-preview-{}-{}-{}-{index}",
                file.team_name, file.channel_name, file.name,
            )))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(40.))
            .px(px(9.))
            .rounded(px(4.))
            .bg(if state.selected_index == Some(index) {
                gpui::rgba((theme.brand_bright << 8) | 31)
            } else {
                gpui::rgba(0x00000000)
            })
            .hover(|style| style.bg(gpui::rgba((theme.surface2 << 8) | 204)))
            .child(fluent_icon(
                if folder {
                    "FolderRegular"
                } else {
                    "DocumentRegular"
                },
                icon_tone,
                16.0,
            ))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "team-file-preview-name-{}-{}-{}-{index}",
                        file.team_name, file.channel_name, file.name,
                    )))
                    .flex_1()
                    .text_size(px(10.))
                    .child(name)
                    .on_click(preview_click(cx, on_action.clone(), action)),
            )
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
            .child(
                div()
                    .id(SharedString::from(format!(
                        "team-file-preview-menu-{}-{}-{}-{index}",
                        file.team_name, file.channel_name, file.name,
                    )))
                    .px(px(5.))
                    .text_color(rgb(theme.muted))
                    .child("⋯")
                    .on_click(preview_click(cx, on_action.clone(), menu_action)),
            )
    });
    let action_bar = div().when(
        state.context_menu_open && state.selected_index.is_some(),
        |element| {
            element
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("team-files-preview-rename")
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(9.))
                        .child(tr(locale, "channel-files.rename", "Renomear"))
                        .on_click(preview_click(
                            cx,
                            on_action.clone(),
                            TeamFileIntent::RenameSelected,
                        )),
                )
                .child(
                    div()
                        .id("team-files-preview-remove")
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(rgb(theme.surface2))
                        .text_size(px(9.))
                        .text_color(rgb(theme.danger))
                        .child(tr(
                            locale,
                            "channel-files.moveToTrash",
                            "Mover para a lixeira",
                        ))
                        .on_click(preview_click(
                            cx,
                            on_action.clone(),
                            TeamFileIntent::RemoveSelected,
                        )),
                )
        },
    );
    let dialog = state
        .dialog
        .map(|kind| {
            let title = match kind {
                TeamFileDialog::CreateFolder => tr(locale, "channel-files.newFolder", "Nova pasta"),
                TeamFileDialog::Rename => tr(locale, "channel-files.rename", "Renomear item"),
                TeamFileDialog::Remove => tr(
                    locale,
                    "channel-files.confirmRemove",
                    "Confirmar remoção do item",
                ),
            };
            let input = if kind == TeamFileDialog::Remove {
                None
            } else {
                let placeholder = if kind == TeamFileDialog::CreateFolder {
                    tr(locale, "channel-files.folderName", "Nome da pasta")
                } else {
                    tr(locale, "channel-files.newName", "Novo nome")
                };
                let mut field = div()
                    .id("team-files-preview-name-input")
                    .h(px(36.))
                    .px(px(9.))
                    .rounded(px(4.))
                    .bg(rgb(theme.surface2))
                    .text_size(px(10.))
                    .text_color(rgb(if state.name_input.is_empty() {
                        theme.muted
                    } else {
                        theme.text
                    }))
                    .child(if state.name_input.is_empty() {
                        placeholder
                    } else {
                        state.name_input.to_owned().into()
                    });
                if let Some(focus) = state.input_focus.clone() {
                    let focus_for_click = focus.clone();
                    field = field.track_focus(&focus).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, window, cx| window.focus(&focus_for_click, cx)),
                    );
                }
                let prior = state.name_input.to_owned();
                let on_action = on_action.clone();
                field = field.on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "enter" || event.keystroke.key == "return" {
                        on_action(this, TeamFileIntent::SubmitDialog, cx);
                        return;
                    }
                    if event.keystroke.key == "escape" {
                        on_action(this, TeamFileIntent::CancelDialog, cx);
                        return;
                    }
                    let mut next = prior.clone();
                    if event.keystroke.key == "backspace" {
                        next.pop();
                    } else if !event.keystroke.modifiers.control
                        && !event.keystroke.modifiers.platform
                        && let Some(character) = event.keystroke.key_char.as_ref()
                        && next.chars().count() < 120
                    {
                        next.push_str(character);
                    }
                    on_action(this, TeamFileIntent::SetNameInput(next), cx);
                }));
                Some(field.into_any_element())
            };
            let body = if kind == TeamFileDialog::Remove {
                let name = state
                    .selected_index
                    .and_then(|index| files.get(index))
                    .map_or("item", |file| file.name.as_str());
                Some(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(format!(
                            "Mover “{name}” para a lixeira?\nO item poderá ser restaurado."
                        ))
                        .into_any_element(),
                )
            } else {
                input
            };
            let accept = TeamFileIntent::SubmitDialog;
            div()
                .flex()
                .flex_col()
                .w(px(380.))
                .gap(px(11.))
                .p(px(18.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .child(title),
                )
                .when(body.is_some(), |element| {
                    element.child(body.unwrap_or_else(|| div().into_any_element()))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(7.))
                        .child(
                            div()
                                .id("team-files-preview-dialog-cancel")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(theme.surface2))
                                .text_size(px(9.))
                                .child(tr(locale, "common.cancel", "Cancelar"))
                                .on_click(preview_click(
                                    cx,
                                    on_action.clone(),
                                    TeamFileIntent::CancelDialog,
                                )),
                        )
                        .child(
                            div()
                                .id("team-files-preview-dialog-confirm")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(4.))
                                .bg(rgb(if kind == TeamFileDialog::Remove {
                                    theme.danger
                                } else {
                                    theme.brand
                                }))
                                .text_size(px(9.))
                                .text_color(rgb(0xffffff))
                                .child(if kind == TeamFileDialog::Remove {
                                    tr(locale, "common.yes", "Sim")
                                } else {
                                    tr(locale, "common.save", "Salvar")
                                })
                                .on_click(preview_click(cx, on_action.clone(), accept)),
                        ),
                )
        })
        .map(|dialog| dialog.into_any_element());
    let heading = if path.is_empty() {
        tr(locale, "channel-files.section", "Arquivos do canal")
    } else {
        path.to_owned().into()
    };
    let folder_action = TeamFileIntent::CreateFolderRequested;
    let upload_action = TeamFileIntent::AddSampleFile;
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
                .gap(px(6.))
                .px(px(12.))
                .h(px(46.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .when(!path.is_empty(), |header| {
                    let back = TeamFileIntent::NavigateBack;
                    header.child(
                        div()
                            .id("team-files-preview-back")
                            .px(px(6.))
                            .text_color(rgb(theme.brand_bright))
                            .child(fluent_icon(
                                "ChevronLeftRegular",
                                file_icon_tone(theme),
                                16.0,
                            ))
                            .on_click(preview_click(cx, on_action.clone(), back)),
                    )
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
                        .id("team-files-preview-create")
                        .px(px(7.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.brand_bright))
                        .child(fluent_icon("FolderAddRegular", file_icon_tone(theme), 16.0))
                        .on_click(preview_click(cx, on_action.clone(), folder_action)),
                )
                .child(
                    div()
                        .id("team-files-preview-upload")
                        .px(px(7.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.brand_bright))
                        .child(fluent_icon(
                            "ArrowUploadRegular",
                            file_icon_tone(theme),
                            16.0,
                        ))
                        .on_click(preview_click(cx, on_action.clone(), upload_action)),
                )
                .child(action_bar),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .px(px(15.))
                .text_size(px(9.))
                .text_color(rgb(theme.muted))
                .child(tr(locale, "channel-files.folder", "Nome"))
                .child(div().flex_1())
                .child("Modificado")
                .child(
                    div()
                        .w(px(68.))
                        .text_color(rgb(theme.muted))
                        .child("Tamanho"),
                ),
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
                .when(is_empty, |element| {
                    element.child(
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
        .when(state.loading, |element| {
            element.child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(9.))
                    .text_color(rgb(theme.muted))
                    .child(tr(locale, "channel-files.loading", "Carregando arquivos…")),
            )
        })
        .when(state.issue.is_some(), |element| {
            element.child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(9.))
                    .text_color(rgb(theme.danger))
                    .child(state.issue.unwrap_or_default().to_owned()),
            )
        })
        .when(state.notice.is_some(), |element| {
            element.child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(px(9.))
                    .text_color(rgb(theme.muted))
                    .child(state.notice.unwrap_or_default().to_owned()),
            )
        })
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
        .when(dialog.is_some(), |element| {
            element.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000066))
                    .child(dialog.unwrap_or_else(|| div().into_any_element())),
            )
        })
}

fn preview_click<T: 'static>(
    cx: &Context<T>,
    on_action: Rc<dyn Fn(&mut T, TeamFileIntent, &mut Context<T>)>,
    action: TeamFileIntent,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |this, _, _, cx| on_action(this, action.clone(), cx))
}

impl Render for TeamChannelFiles {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                    gpui::rgba(0x00000000)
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_folder {
                                this.current_path = path.clone();
                                this.selected_index = None;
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
                        .child(fluent_icon("ChevronLeftRegular", icon_tone, 16.0))
                        .tooltip(move |_, cx| cx.new(|_| StyledToolTip::new(t, "Voltar")).into())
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
                    .gap(px(8.))
                    .child(
                        div()
                            .id("team-files-create-folder")
                            .px(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(t.brand_bright))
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
                    )
                    .child(
                        div()
                            .id("team-files-upload")
                            .px(px(7.))
                            .text_size(px(10.))
                            .text_color(rgb(t.brand_bright))
                            .child(fluent_icon("ArrowUploadRegular", icon_tone, 16.0))
                            .tooltip(move |_, cx| {
                                cx.new(|_| {
                                    StyledToolTip::new(
                                        t,
                                        tr(
                                            l,
                                            "channel-files.uploadLimit",
                                            "Adicionar arquivo de exemplo",
                                        ),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_sample_file();
                                cx.notify();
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_dialog(TeamFileDialog::Remove, cx);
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
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.line))
                .bg(rgb(t.background))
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
                                .text_color(rgb(0xffffff))
                                .child(if remove_dialog {
                                    tr(l, "common.yes", "Sim")
                                } else if let Some((_, _, label)) = dialog.as_ref() {
                                    label.clone()
                                } else {
                                    tr(l, "common.save", "Salvar")
                                })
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
                    .child("Modificado")
                    .child(div().w(px(68.)).text_color(rgb(t.muted)).child("Tamanho")),
            )
            .child(list)
            .when(menu.is_some(), |element| {
                element.child(menu.unwrap_or_else(div))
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
                        "channel-files.localStorageNotice",
                        "Arquivos de demonstração locais · nenhuma integração com armazenamento",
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
                        .bg(gpui::rgba(0x00000066))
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
