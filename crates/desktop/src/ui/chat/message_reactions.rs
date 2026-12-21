//! Message reaction surfaces. The view sends existing ChatAction intents; the
//! backend remains responsible for persistence, transport and reconciliation.
use super::*;
use crate::domain::message::reaction_unicode;

impl ChatView {
    pub(super) fn render_message_reaction_chips(
        &mut self,
        message_index: usize,
        message: &ChatMessage,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let chat_id = self.selected_chat_id().to_owned();
        let emoji_cache = self.ensure_reaction_emoji_image_cache(cx);
        let image_cache = self.ensure_message_image_cache(cx);
        let media_urls = self.message_media.clone();
        let mut groups: Vec<(String, Vec<MessageReaction>)> = Vec::new();
        for reaction in &message.reactions {
            let group_key = reaction_group_key(&reaction.reaction_type);
            if let Some((_, variants)) = groups.iter_mut().find(|(key, _)| *key == group_key) {
                variants.push(reaction.clone());
            } else {
                groups.push((group_key, vec![reaction.clone()]));
            }
        }
        let message_id = message.id.clone();
        let chips = groups
            .into_iter()
            .enumerate()
            .map(|(index, (glyph, variants))| {
                let own_reaction = variants.iter().find(|reaction| reaction.is_mine);
                let own = own_reaction.is_some();
                let reaction_type = own_reaction
                    .map(|reaction| reaction.reaction_type.clone())
                    .unwrap_or_else(|| glyph.clone());
                let count = variants.iter().map(|reaction| reaction.count).sum::<u32>();
                let custom_content_id = variants
                    .iter()
                    .find_map(|reaction| reaction.custom_content_id.clone());
                let custom_label = variants
                    .iter()
                    .find_map(|reaction| {
                        reaction
                            .display_name
                            .as_deref()
                            .filter(|name| !name.trim().is_empty())
                    })
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        tr(locale, "reaction.customEmoji", "Emoji personalizado").to_string()
                    });
                let pending = variants.iter().any(|reaction| {
                    self.pending_reaction_mutations.contains_key(&(
                        chat_id.clone(),
                        message_id.clone(),
                        reaction.reaction_type.clone(),
                    ))
                });
                let mut names = variants
                    .iter()
                    .flat_map(|reaction| reaction.people.iter())
                    .map(|person| {
                        person
                            .display_name
                            .as_deref()
                            .filter(|name| !name.trim().is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                tr(locale, "reaction.participant", "Participante").to_string()
                            })
                    })
                    .collect::<Vec<_>>();
                names.dedup();
                let title = format!(
                    "{}{}{}",
                    tr(
                        locale,
                        if own {
                            "reaction.removeMine"
                        } else {
                            "reaction.addMine"
                        },
                        if own {
                            "Remover sua reação"
                        } else {
                            "Adicionar sua reação"
                        },
                    ),
                    if names.is_empty() { "" } else { " · " },
                    names.join(", ")
                );
                let tooltip = if pending {
                    format!(
                        "{title} ({})",
                        tr(locale, "reaction.syncing", "sincronizando")
                    )
                } else {
                    title
                };
                let message_id_for_click = message_id.clone();
                let emoji = glyph.clone();
                let emoji_cache = emoji_cache.clone();
                let emoji_view = if let Some(hosted_id) = custom_content_id.as_deref() {
                    let media_key = serde_json::to_string(&[
                        chat_id.as_str(),
                        message_id.as_str(),
                        "hosted",
                        hosted_id,
                    ])
                    .unwrap_or_default();
                    let source = media_urls
                        .get(&media_key)
                        .and_then(serde_json::Value::as_str)
                        .filter(|source| !source.is_empty() && *source != "error")
                        .map(str::to_owned);
                    if let Some(source) = source {
                        img(ImageSource::from(source))
                            .size(px(16.))
                            .object_fit(ObjectFit::Contain)
                            .image_cache(&image_cache)
                            .with_fallback({
                                let fallback = custom_label.clone();
                                move || {
                                    div()
                                        .max_w(px(48.))
                                        .overflow_hidden()
                                        .text_size(px(8.))
                                        .child(fallback.clone())
                                        .into_any_element()
                                }
                            })
                            .into_any_element()
                    } else {
                        div()
                            .max_w(px(48.))
                            .overflow_hidden()
                            .text_size(px(8.))
                            .child(custom_label.clone())
                            .into_any_element()
                    }
                } else {
                    let mut glyphs = variants
                        .iter()
                        .map(|reaction| reaction_unicode(&reaction.reaction_type).to_owned())
                        .collect::<Vec<_>>();
                    glyphs.dedup();
                    if glyphs.len() > 1 {
                        div()
                            .flex()
                            .items_center()
                            .children(
                                glyphs
                                    .into_iter()
                                    .take(2)
                                    .map(|glyph| render_reaction_emoji(&glyph, 16., &emoji_cache)),
                            )
                            .into_any_element()
                    } else {
                        render_reaction_emoji(&emoji, 16., &emoji_cache)
                    }
                };
                let mut chip = div()
                    .id(SharedString::from(format!(
                        "message-{message_index}-reaction-chip-{index}"
                    )))
                    .h(px(24.))
                    .min_w(px(32.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if own { theme.brand_bright } else { theme.line }))
                    .bg(if own {
                        theme.color("brandWash")
                    } else {
                        rgb(theme.surface2)
                    })
                    .text_color(rgb(if own { theme.text } else { theme.muted }))
                    .when(custom_content_id.is_none(), |element| {
                        element
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|style| {
                                style.border_1().border_color(rgb(theme.brand_bright))
                            })
                            .hover(|style| style.bg(theme.color("surface3")))
                    })
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                            .into()
                    })
                    .child(emoji_view)
                    .child(
                        div()
                            .text_size(px(10.))
                            .line_height(px(12.))
                            .child(count.to_string()),
                    );
                if custom_content_id.is_none() {
                    chip = chip.on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_message_reaction(
                            message_index,
                            &message_id_for_click,
                            &reaction_type,
                            own,
                            cx,
                        );
                    }));
                }
                chip
            });
        let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let mut row = div()
            .pl(px(7.))
            .mt(px(-crate::ui::theme::chat_layout::REACTION_OVERLAP))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .children(chips);
        let anchor_view = cx.entity().downgrade();
        let picker_open = self.reaction_picker_message_index == Some(message_index);
        let capture_anchor = (picker_open && self.reaction_picker_from_chip)
            || (!picker_open && self.message_hovered_index == Some(message_index));
        row = row.child(
            div()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(rgb(theme.line))
                .bg(theme.color("chatMenuBackground"))
                .text_color(rgb(theme.muted))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                .child(
                    div()
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::assets::fluent_icon("EmojiAddRegular", tone, 13.)),
                )
                .on_children_prepainted(move |children, window, app| {
                    if capture_anchor
                        && let Some(bounds) = children.first().copied()
                        && bounds.contains(&window.mouse_position())
                        && let Some(view) = anchor_view.upgrade()
                    {
                        view.update(app, |this, cx| {
                            if this.reaction_picker_anchor != Some(bounds)
                                || this.reaction_picker_anchor_message_index != Some(message_index)
                                || this.reaction_picker_anchor_from_chip != Some(true)
                            {
                                this.reaction_picker_anchor = Some(bounds);
                                this.reaction_picker_anchor_message_index = Some(message_index);
                                this.reaction_picker_anchor_from_chip = Some(true);
                                cx.notify();
                            }
                        });
                    }
                })
                .id(SharedString::from(format!(
                    "message-{message_index}-reaction-chip-add"
                )))
                .focusable()
                .tab_stop(true)
                .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                .tooltip(move |_, cx| {
                    cx.new(|_| {
                        StyledToolTip::new(theme, tr(locale, "reaction.add", "Adicionar reação"))
                    })
                    .into()
                })
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.prefetch_reaction_picker_initial_images(cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_reaction_picker(message_index, true, window, cx);
                })),
        );
        row.into_any_element()
    }

    pub(super) fn render_message_reactions(
        &mut self,
        message_index: usize,
        message: &ChatMessage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if message.delivery_state == "deleted" {
            return div().into_any_element();
        }
        let theme = self.theme;
        let locale = self.locale;
        let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let hovered = self.message_hovered_index == Some(message_index)
            || self.reaction_picker_message_index == Some(message_index)
            || (self.message_actions_open
                && self.message_action_key.as_deref()
                    == Some(message_projection_key(message).as_str()));
        let picker_open = self.reaction_picker_message_index == Some(message_index);
        let can_react = message.delivery_state == "sent";
        let can_change = can_react && message.mine && !message.sender_id.is_empty();
        let message_id = message.id.clone();
        let chat_id = self.selected_chat_id().to_owned();
        let emoji_cache = can_react.then(|| self.ensure_reaction_emoji_image_cache(cx));
        let mut toolbar = div()
            .id(SharedString::from(format!(
                "message-reactions-{message_index}"
            )))
            .h(px(36.))
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .rounded(px(8.))
            .bg(theme.color("chatMenuBackground"))
            .border_1()
            .border_color(rgb(theme.line))
            .shadow(crate::ui::shared::floating_surface_shadow());
        if let Some(emoji_cache) = emoji_cache.as_ref() {
            for (reaction_index, reaction) in reaction_emoji_catalog::DEFAULT_RECENTS
                .iter()
                .take(4)
                .enumerate()
            {
                let emoji = (*reaction).to_owned();
                let display_emoji = crate::domain::appearance_settings::apply_default_skin_tone(
                    &emoji,
                    self.emoji_skin_tone,
                );
                let target = message_id.clone();
                let reaction_group = reaction_group_key(&emoji);
                let own_reaction = message.reactions.iter().find(|item| {
                    item.is_mine && reaction_group_key(&item.reaction_type) == reaction_group
                });
                let is_mine = own_reaction.is_some();
                let reaction_type = own_reaction
                    .map(|item| item.reaction_type.clone())
                    .unwrap_or_else(|| display_emoji.clone());
                let pending = self.pending_reaction_mutations.keys().any(
                    |(pending_chat, pending_message, pending_reaction)| {
                        pending_chat == &chat_id
                            && pending_message == &message_id
                            && reaction_group_key(pending_reaction) == reaction_group
                    },
                );
                let reaction_label = tr(
                    locale,
                    &format!("reaction.reactions.{reaction_index}"),
                    &emoji,
                )
                .to_string();
                let image_cache = emoji_cache.clone();
                let hover_glyph = display_emoji.clone();
                let emoji_hovered =
                    self.reaction_hovered_emoji.as_deref() == Some(display_emoji.as_str());
                let emoji_view = if cx.reduce_motion() {
                    render_reaction_emoji(&display_emoji, 20., &image_cache)
                } else {
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(20.))
                        .line_height(px(20.))
                        .child(reaction_emoji_content(&display_emoji, &image_cache))
                        .with_animation(
                            (
                                SharedString::from(format!("reaction-zoom-{message_id}-{emoji}")),
                                emoji_hovered as usize,
                            ),
                            Animation::new(Duration::from_millis(100)),
                            move |element, progress| {
                                element.size(px(if emoji_hovered {
                                    20. + 2. * progress
                                } else {
                                    22. - 2. * progress
                                }))
                            },
                        )
                        .into_any_element()
                };
                let mut button = div()
                    .id(SharedString::from(format!(
                        "message-{message_index}-react-{emoji}"
                    )))
                    .size(px(28.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if is_mine {
                        theme.color("brandWash")
                    } else {
                        theme.color("transparent")
                    })
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                    .when(!pending, |element| {
                        element.hover(|style| style.bg(theme.color("surface3")))
                    })
                    .when(pending, |element| element.opacity(0.5))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, reaction_label.clone()))
                            .into()
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.reaction_hovered_emoji = hovered.then(|| hover_glyph.clone());
                        cx.notify();
                    }))
                    .child(emoji_view);
                if !pending {
                    button = button.on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_message_reaction(
                            message_index,
                            &target,
                            &reaction_type,
                            is_mine,
                            cx,
                        );
                    }));
                }
                toolbar = toolbar.child(button);
            }

            let anchor_view = cx.entity().downgrade();
            let capture_anchor = (picker_open && !self.reaction_picker_from_chip)
                || (!picker_open && self.message_hovered_index == Some(message_index));
            let add_icon = div()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme.muted))
                .cursor_pointer()
                .hover(|style| style.bg(theme.color("surface3")))
                .child(crate::ui::assets::fluent_icon("EmojiAddRegular", tone, 16.));
            let add_button = div()
                .size(px(28.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .child(add_icon)
                .on_children_prepainted(move |children, window, app| {
                    if capture_anchor
                        && let Some(bounds) = children.first().copied()
                        && bounds.contains(&window.mouse_position())
                        && let Some(view) = anchor_view.upgrade()
                    {
                        view.update(app, |this, cx| {
                            if this.reaction_picker_anchor != Some(bounds)
                                || this.reaction_picker_anchor_message_index != Some(message_index)
                                || this.reaction_picker_anchor_from_chip != Some(false)
                            {
                                this.reaction_picker_anchor = Some(bounds);
                                this.reaction_picker_anchor_message_index = Some(message_index);
                                this.reaction_picker_anchor_from_chip = Some(false);
                                cx.notify();
                            }
                        });
                    }
                })
                .id(SharedString::from(format!(
                    "message-{message_index}-add-reaction"
                )))
                .focusable()
                .tab_stop(true)
                .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.prefetch_reaction_picker_initial_images(cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.reaction_picker_message_index == Some(message_index) {
                        this.close_reaction_picker(cx);
                    } else {
                        this.open_reaction_picker(message_index, false, window, cx);
                    }
                }));
            toolbar = toolbar.child(add_button);

            if can_change {
                toolbar = toolbar.child(
                    div()
                        .mx(px(2.))
                        .h(px(20.))
                        .w(px(1.))
                        .flex_shrink_0()
                        .bg(rgb(theme.line)),
                );
                let edit_key = message_projection_key(message);
                toolbar = toolbar.child(
                    div()
                        .id(SharedString::from(format!("message-{message_index}-edit")))
                        .size(px(28.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(theme.muted))
                        .cursor_pointer()
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(|style| {
                            style.border_1().border_color(rgb(theme.brand_bright))
                        })
                        .hover(|style| style.bg(theme.color("surface3")))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    theme,
                                    tr(locale, "message-actions.edit", "Editar mensagem"),
                                )
                            })
                            .into()
                        })
                        .child(crate::ui::assets::fluent_icon("EditRegular", tone, 15.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.message_action_key = Some(edit_key.clone());
                            this.open_edit_message(cx);
                        })),
                );
            }
        }
        if can_react {
            let quoted = message.clone();
            toolbar = toolbar
                .child(div().w(px(1.)).h(px(20.)).mx(px(2.)).bg(rgb(theme.line)))
                .child(
                    div()
                        .id(SharedString::from(format!("message-{message_index}-quote")))
                        .size(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .focusable()
                        .tab_stop(true)
                        .focus_visible(|style| {
                            style.border_1().border_color(rgb(theme.brand_bright))
                        })
                        .hover(|style| style.bg(theme.color("surface3")))
                        .tooltip(move |_, cx| {
                            cx.new(|_| {
                                StyledToolTip::new(
                                    theme,
                                    tr(locale, "message-actions.reply", "Responder"),
                                )
                            })
                            .into()
                        })
                        .child(crate::ui::assets::fluent_icon(
                            "TextQuoteRegular",
                            tone,
                            15.,
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.begin_quote_reply(&quoted, cx);
                            this.close_reaction_picker(cx);
                        })),
                );
        }
        toolbar = toolbar.child(
            div()
                .id(SharedString::from(format!(
                    "message-{message_index}-more-actions"
                )))
                .size(px(28.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme.muted))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                .hover(|style| style.bg(theme.color("surface3")))
                .child(crate::ui::assets::fluent_icon(
                    "MoreHorizontalRegular",
                    tone,
                    14.,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_message_actions(message_index, cx);
                })),
        );
        let toolbar = div()
            .absolute()
            .bottom_full()
            .right(px(0.))
            .pb(px(4.))
            .occlude()
            .child(toolbar)
            .id(SharedString::from(format!(
                "message-toolbar-hit-{message_index}"
            )))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.set_message_reaction_hover(message_index, 1, *hovered, cx);
            }));
        let toolbar = if hovered && !cx.reduce_motion() {
            toolbar
                .with_animation(
                    ("message-reaction-toolbar", message_index),
                    Animation::new(Duration::from_millis(100)),
                    |element, progress| element.opacity(progress),
                )
                .into_any_element()
        } else if hovered {
            toolbar.into_any_element()
        } else {
            toolbar.hidden().into_any_element()
        };
        // Paint and hit-test above adjacent virtual rows, below the emoji picker.
        deferred(toolbar).priority(10).into_any_element()
    }

    pub(super) fn set_message_reaction_hover(
        &mut self,
        index: usize,
        region: usize,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        for active_region in &mut self.message_reaction_hover_regions {
            if let Some(active) = *active_region
                && self
                    .messages
                    .get(active)
                    .is_none_or(|message| message.delivery_state == "deleted")
            {
                *active_region = None;
            }
        }
        if self.message_hovered_index.is_some_and(|active| {
            self.messages
                .get(active)
                .is_none_or(|message| message.delivery_state == "deleted")
        }) {
            self.message_hovered_index = None;
            self.reaction_hovered_emoji = None;
        }
        if self
            .messages
            .get(index)
            .is_none_or(|message| message.delivery_state == "deleted")
        {
            return;
        }
        if self
            .reaction_picker_message_index
            .is_some_and(|active| active != index)
        {
            return;
        }
        // The bubble and toolbar have separate hitboxes. A leave from either
        // must not cancel an enter from the other, regardless of event order.
        if hovered {
            self.message_reaction_hover_regions[region] = Some(index);
        } else if self.message_reaction_hover_regions[region] == Some(index) {
            self.message_reaction_hover_regions[region] = None;
        }
        self.message_hover_dismiss_task = None;
        let active =
            self.message_reaction_hover_regions[1].or(self.message_reaction_hover_regions[0]);
        if let Some(active) = active {
            if self.message_hovered_index != Some(active) {
                self.message_hovered_index = Some(active);
                cx.notify();
            }
        } else if let Some(previous) = self.message_hovered_index {
            // Only bridge the short gap; the independent region state owns
            // hover while the pointer rests. At most one task exists per view.
            self.message_hover_dismiss_task = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.message_hovered_index == Some(previous)
                        && this
                            .message_reaction_hover_regions
                            .iter()
                            .all(Option::is_none)
                    {
                        this.message_hovered_index = None;
                        this.reaction_hovered_emoji = None;
                        cx.notify();
                    }
                });
            }));
        }
    }

    pub(super) fn open_reaction_picker(
        &mut self,
        index: usize,
        from_chip: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reaction_picker_message_index == Some(index)
            && self.reaction_picker_from_chip == from_chip
        {
            self.close_reaction_picker(cx);
            return;
        }
        let Some(message) = self
            .messages
            .get(index)
            .filter(|message| message.delivery_state == "sent")
        else {
            return;
        };
        let message_id = message.id.clone();
        self.prefetch_reaction_picker_initial_images(cx);
        let anchor_matches = self.reaction_picker_anchor_message_index == Some(index)
            && self.reaction_picker_anchor_from_chip == Some(from_chip);
        self.reaction_picker_message_id = Some(message_id);
        self.reaction_picker_message_index = Some(index);
        self.message_hover_dismiss_task = None;
        self.message_hovered_index = Some(index);
        self.reaction_picker_from_chip = from_chip;
        if !anchor_matches {
            self.reaction_picker_anchor = None;
            self.reaction_picker_anchor_message_index = None;
            self.reaction_picker_anchor_from_chip = None;
        }
        self.reaction_picker_query.clear();
        self.reaction_picker_category = "recent".into();
        self.message_actions_open = false;
        let input = self.ensure_reaction_picker_search(cx);
        input.update(cx, |field, field_cx| {
            field.set_text(String::new(), field_cx);
            window.focus(&field.focus_handle(), field_cx);
        });
        cx.notify();
    }

    fn prefetch_reaction_picker_initial_images(&mut self, cx: &mut Context<Self>) {
        let cache = self.ensure_reaction_emoji_image_cache(cx);
        let glyphs = if self.reaction_picker_recent.is_empty() {
            reaction_emoji_catalog::DEFAULT_RECENTS
                .iter()
                .take(6)
                .map(|glyph| (*glyph).to_owned())
                .collect::<Vec<_>>()
        } else {
            self.reaction_picker_recent
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
        };
        let resources = glyphs
            .iter()
            .filter_map(|glyph| reaction_emoji_catalog::asset(glyph))
            .map(|asset| {
                gpui::Resource::Uri(
                    format!("{TEAMS_EMOTICON_CDN}/{}/default/100_f.png", asset.id).into(),
                )
            })
            .collect::<Vec<_>>();
        cache.update(cx, |cache, cx| {
            for resource in &resources {
                cache.prefetch_resource(resource, cx);
            }
        });
    }

    pub(super) fn render_reaction_picker_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = self.reaction_picker_message_index?;
        let Some(message) = self.messages.get(index).filter(|message| {
            Some(&message.id) == self.reaction_picker_message_id.as_ref()
                && message.delivery_state == "sent"
        }) else {
            self.close_reaction_picker(cx);
            return None;
        };
        let message_id = message.id.clone();
        let anchor = self.reaction_picker_anchor?;
        let viewport = self.message_scroll_handle.list.viewport_bounds();
        if anchor.bottom() < viewport.top() || anchor.top() > viewport.bottom() {
            self.close_reaction_picker(cx);
            return None;
        }
        let above = (anchor.top() - viewport.top() - px(8.)).max(px(0.));
        let below = (viewport.bottom() - anchor.bottom() - px(8.)).max(px(0.));
        let place_above = above >= px(360.) || above >= below;
        let width = (viewport.size.width - px(16.)).max(px(0.)).min(px(344.));
        let height = if place_above { above } else { below }.min(px(360.));
        if width <= px(0.) || height <= px(0.) {
            return None;
        }
        let left = (anchor.right() - width)
            .max(viewport.left() + px(8.))
            .min(viewport.right() - width - px(8.));
        let (target, corner, offset) = if place_above {
            (Anchor::TopRight, Anchor::BottomRight, px(-8.))
        } else {
            (Anchor::BottomRight, Anchor::TopRight, px(8.))
        };
        let picker = self.render_reaction_picker(index, &message_id, width, height, cx);
        Some(
            deferred(
                anchored()
                    .attach(anchor, target)
                    .anchor(corner)
                    .offset(point(left + width - anchor.right(), offset))
                    .snap_to_window_with_margin(px(8.))
                    .child(picker),
            )
            .priority(100)
            .into_any_element(),
        )
    }

    pub(super) fn render_reaction_picker(
        &mut self,
        message_index: usize,
        message_id: &str,
        panel_width: Pixels,
        panel_height: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let locale = self.locale;
        let tone = if theme.variant == crate::ui::theme::ThemeVariant::HighContrast {
            "brand"
        } else if theme.is_dark {
            "muted"
        } else {
            "light"
        };
        let search = self.ensure_reaction_picker_search(cx);
        let placeholder = tr(
            locale,
            "reaction.search",
            "Pesquisar emojis, GIFs ou adesivos",
        )
        .to_string();
        search.update(cx, |field, field_cx| {
            field.set_theme_locale(theme, locale, field_cx);
            field.configure(true, None, Some(placeholder), field_cx);
        });
        let search_view = search.clone();
        let emoji_cache = self.ensure_reaction_emoji_image_cache(cx);
        let query = self.reaction_picker_query.trim().to_lowercase();
        let category = self.reaction_picker_category.clone();
        let categories = reaction_emoji_catalog::categories();
        let all_items = (!query.is_empty()).then(|| {
            categories
                .iter()
                .flat_map(|category| category.items.iter())
                .collect::<Vec<_>>()
        });
        let (heading, entries, is_search) = if !query.is_empty() {
            let mut seen = HashSet::new();
            let entries = all_items
                .as_ref()
                .into_iter()
                .flat_map(|items| items.iter().copied())
                .filter(|item| {
                    seen.insert(item.glyph.as_str())
                        && (item.glyph.to_lowercase().contains(&query)
                            || (locale.resolved() == Locale::PtBr
                                && item.label.to_lowercase().contains(&query)))
                })
                .take(240)
                .cloned()
                .collect::<Vec<_>>();
            (
                tr(locale, "reaction.results", "Resultados").to_string(),
                entries,
                true,
            )
        } else if category == "organization" {
            (
                tr(
                    locale,
                    "reaction.categories.organization",
                    "Emoji da organização",
                )
                .to_string(),
                Vec::new(),
                false,
            )
        } else if category == "recent" {
            let entries = if self.reaction_picker_recent.is_empty() {
                reaction_emoji_catalog::DEFAULT_RECENTS
                    .iter()
                    .enumerate()
                    .map(|(index, glyph)| reaction_emoji_catalog::EmojiEntry {
                        glyph: (*glyph).to_owned(),
                        label: tr(locale, &format!("reaction.reactions.{index}"), glyph)
                            .to_string(),
                    })
                    .collect()
            } else {
                self.reaction_picker_recent
                    .iter()
                    .filter_map(|glyph| {
                        categories
                            .iter()
                            .flat_map(|category| category.items.iter())
                            .find(|item| item.glyph == *glyph)
                            .cloned()
                            .or_else(|| {
                                Some(reaction_emoji_catalog::EmojiEntry {
                                    glyph: glyph.clone(),
                                    label: glyph.clone(),
                                })
                            })
                    })
                    .collect()
            };
            (
                tr(locale, "reaction.recent", "Recentes").to_string(),
                entries,
                false,
            )
        } else {
            let category_data = categories.iter().find(|item| item.id == category);
            let key = format!("reaction.categories.{category}");
            let fallback = category_data.map_or("Emojis", |item| item.id.as_str());
            (
                tr(locale, &key, fallback).to_string(),
                category_data
                    .map(|item| item.items.clone())
                    .unwrap_or_default(),
                false,
            )
        };
        let unique_entries = {
            let mut seen = HashSet::new();
            entries
                .into_iter()
                .filter(|item| seen.insert(item.glyph.clone()))
                .collect::<Vec<_>>()
        };
        let loading_initial_emojis = emoji_cache.update(cx, |cache, app| {
            unique_entries.iter().take(6).any(|entry| {
                reaction_emoji_catalog::asset(&entry.glyph).is_some_and(|asset| {
                    let resource = gpui::Resource::Uri(
                        format!("{TEAMS_EMOTICON_CDN}/{}/default/100_f.png", asset.id).into(),
                    );
                    !cache.is_resource_ready(&resource, app)
                })
            })
        });
        let reduce_motion = cx.reduce_motion();
        let default_recent =
            category == "recent" && query.is_empty() && self.reaction_picker_recent.is_empty();
        let clear_search = search_view.clone();
        let mut search_box = div()
            .h(px(32.))
            .flex_1()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .rounded(px(6.))
            .border_b_2()
            .border_color(rgb(theme.brand_bright))
            .bg(theme.color("messageQuoteBackground"))
            .child(div().flex_1().min_w(px(0.)).child(search_view))
            .child(crate::ui::assets::fluent_icon("SearchRegular", tone, 15.));
        if !query.is_empty() {
            let clear_search = clear_search.clone();
            search_box = search_box.child(
                div()
                    .id("chat-reaction-picker-clear-search")
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .text_color(rgb(theme.muted))
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                    .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                    .child(crate::ui::assets::fluent_icon("DismissRegular", tone, 13.))
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            StyledToolTip::new(
                                theme,
                                tr(locale, "reaction.clear", "Limpar pesquisa"),
                            )
                        })
                        .into()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.reaction_picker_query.clear();
                        clear_search.update(cx, |field, field_cx| {
                            field.set_text(String::new(), field_cx);
                            window.focus(&field.focus_handle(), field_cx);
                        });
                        cx.notify();
                    })),
            );
        }
        let message_id = message_id.to_owned();
        let emoji_buttons = unique_entries
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                let glyph = entry.glyph.clone();
                let label = if default_recent {
                    entry.label.clone()
                } else {
                    format!("{} {}", tr(locale, "reaction.emoji", "Emoji"), entry.glyph)
                };
                let target = message_id.clone();
                let image_cache = emoji_cache.clone();
                let tooltip = label;
                div()
                    .w_full()
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "chat-reaction-picker-emoji-{message_index}-{index}"
                            )))
                            .size(px(36.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|style| {
                                style.border_1().border_color(rgb(theme.brand_bright))
                            })
                            .hover(|style| style.bg(rgb(theme.color_rgb("surface3"))))
                            .tooltip(move |_, cx| {
                                cx.new(|_| StyledToolTip::new(theme, tooltip.clone()))
                                    .into()
                            })
                            .child(render_reaction_emoji(&glyph, 28., &image_cache))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remember_reaction(&glyph);
                                let own = this
                                    .messages
                                    .get(message_index)
                                    .and_then(|message| {
                                        message.reactions.iter().find(|reaction| {
                                            reaction.is_mine
                                                && reaction_group_key(&reaction.reaction_type)
                                                    == reaction_group_key(&glyph)
                                        })
                                    })
                                    .map(|reaction| reaction.reaction_type.clone());
                                let is_mine = own.is_some();
                                let reaction_type = own.unwrap_or_else(|| {
                                    crate::domain::appearance_settings::apply_default_skin_tone(
                                        &glyph,
                                        this.emoji_skin_tone,
                                    )
                                });
                                this.toggle_message_reaction(
                                    message_index,
                                    &target,
                                    &reaction_type,
                                    is_mine,
                                    cx,
                                );
                                this.close_reaction_picker(cx);
                            })),
                    )
            })
            .collect::<Vec<_>>();
        let no_results = is_search && emoji_buttons.is_empty();
        let organization_unavailable = !is_search && category == "organization";
        let mut emoji_grid = div()
            .id("chat-reaction-picker-grid")
            .grid()
            .grid_cols(7)
            .content_start()
            .min_h(px(0.))
            .flex_1()
            .overflow_y_scroll()
            .pb(px(8.));
        for emoji in emoji_buttons {
            emoji_grid = emoji_grid.child(emoji);
        }
        let tabs = reaction_emoji_catalog::CATEGORY_ICONS
            .into_iter()
            .map(|(id, icon)| {
                let selected = category == id && query.is_empty();
                let category_id = id.to_owned();
                let search_view = search.clone();
                let tab_label = if id == "recent" {
                    tr(locale, "reaction.recent", "Recentes").to_string()
                } else {
                    tr(locale, &format!("reaction.categories.{id}"), id).to_string()
                };
                div()
                    .id(SharedString::from(format!("reaction-category-{id}")))
                    .size(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(rgb(if selected {
                        theme.brand_bright
                    } else {
                        theme.muted
                    }))
                    .when(selected, |element| {
                        element.bg(rgb(theme.color_rgb("surface3")))
                    })
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.border_1().border_color(rgb(theme.brand_bright)))
                    .tooltip(move |_, cx| {
                        cx.new(|_| StyledToolTip::new(theme, tab_label.clone()))
                            .into()
                    })
                    .child(crate::ui::assets::fluent_icon(
                        icon,
                        if selected { "brand" } else { tone },
                        15.,
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reaction_picker_category = category_id.clone();
                        this.reaction_picker_query.clear();
                        search_view.update(cx, |field, field_cx| {
                            field.set_text(String::new(), field_cx);
                        });
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let no_results_label = tr(locale, "reaction.empty", "Nenhum emoji encontrado");
        let organization_label = tr(
            locale,
            "reaction.organizationUnavailable",
            "Os emojis personalizados da organização não estão disponíveis nesta API.",
        );
        let unavailable_label = tr(
            locale,
            "reaction.unavailable",
            "Não disponível nesta origem",
        );
        let results_title = heading;
        div()
            .id("chat-message-reaction-picker")
            .w(panel_width)
            .h(panel_height)
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(theme.color("chatMenuBackground"))
            .text_color(rgb(theme.text))
            .shadow(crate::ui::shared::floating_surface_shadow())
            .child(
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(search_box),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(12.))
                    .pt(px(8.))
                    .child(
                        div()
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .mb(px(4.))
                            .child(results_title)
                            .when(loading_initial_emojis, |element| {
                                let spinner = gpui::svg()
                                    .data(include_bytes!(
                                        "../../../assets/fluent/SpinnerIosRegular-muted.svg"
                                    ))
                                    .size(px(15.))
                                    .flex_none()
                                    .text_color(rgb(theme.brand_bright));
                                let spinner = if reduce_motion {
                                    spinner.into_any_element()
                                } else {
                                    spinner
                                        .with_animation(
                                            "reaction-picker-image-loading",
                                            Animation::new(Duration::from_millis(950))
                                                .repeat()
                                                .with_max_fps(24.),
                                            |icon, progress| {
                                                icon.with_transformation(
                                                    gpui::Transformation::rotate(gpui::Radians(
                                                        progress * std::f32::consts::TAU,
                                                    )),
                                                )
                                            },
                                        )
                                        .into_any_element()
                                };
                                element.child(
                                    div()
                                        .id("chat-reaction-picker-loading")
                                        .size(px(20.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(spinner),
                                )
                            })
                            .when(organization_unavailable, |element| {
                                element.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(theme.muted))
                                        .child(unavailable_label),
                                )
                            }),
                    )
                    .when(organization_unavailable, |element| {
                        element.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .items_center()
                                .justify_center()
                                .gap(px(8.))
                                .px(px(20.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(crate::ui::assets::fluent_icon("BuildingRegular", tone, 22.))
                                .child(organization_label),
                        )
                    })
                    .when(!organization_unavailable, |element| {
                        element.child(if no_results {
                            div()
                                .flex()
                                .flex_1()
                                .items_start()
                                .justify_center()
                                .pt(px(20.))
                                .text_size(px(11.))
                                .text_color(rgb(theme.muted))
                                .child(no_results_label)
                                .into_any_element()
                        } else {
                            emoji_grid.into_any_element()
                        })
                    }),
            )
            .child(
                div()
                    .h(px(36.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(1.))
                    .px(px(4.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .bg(theme.color("chatMenuBackground"))
                    .children(tabs),
            )
            .on_mouse_down_out(cx.listener(move |this, _, window, cx| {
                let clicked_trigger = this
                    .reaction_picker_anchor
                    .is_some_and(|bounds| bounds.contains(&window.mouse_position()));
                if !clicked_trigger {
                    this.close_reaction_picker(cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close_reaction_picker(cx);
                    if let Some(input) = &this.composer_input {
                        input.update(cx, |input, cx| input.focus(window, cx));
                    }
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }

    pub(super) fn close_reaction_picker(&mut self, cx: &mut Context<Self>) {
        self.reaction_picker_message_index = None;
        self.reaction_picker_message_id = None;
        self.reaction_picker_anchor = None;
        self.reaction_picker_anchor_message_index = None;
        self.reaction_picker_anchor_from_chip = None;
        self.reaction_picker_query.clear();
        self.reaction_picker_category = "recent".into();
        if let Some(search) = self.reaction_picker_search.clone() {
            search.update(cx, |field, field_cx| {
                field.set_text(String::new(), field_cx);
            });
        }
        cx.notify();
    }
}
