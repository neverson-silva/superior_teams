#![forbid(unsafe_code)]

//! Standalone Fluent token, theme, foundation, and GPUI component layer.
//!
//! This crate has no dependency on the Superior application. It is a separate
//! Cargo workspace so it can be built, inspected, and used on its own.

pub mod color;
pub mod components;
pub mod foundations;
pub mod gallery;
pub mod storybook;
pub mod theme;
pub mod upstream;

#[cfg(test)]
mod public_api_contract;

pub use color::Color;
pub use theme::{
    ProductTokens, ResolvedTheme, SemanticColors, ThemeId, ThemeOverrides, ThemeResolver,
};

#[cfg(test)]
mod tests {
    use super::{
        Color, ThemeId, ThemeOverrides, ThemeResolver, components, storybook,
        upstream::{self, UpstreamTheme},
    };

    const UPSTREAM_THEMES: [UpstreamTheme; 7] = [
        UpstreamTheme::TeamsDark,
        UpstreamTheme::TeamsDarkV21,
        UpstreamTheme::TeamsHighContrast,
        UpstreamTheme::TeamsLight,
        UpstreamTheme::TeamsLightV21,
        UpstreamTheme::WebDark,
        UpstreamTheme::WebLight,
    ];

    #[test]
    fn hex_colors_preserve_alpha_and_compute_contrast() {
        let transparent_red = Color::parse_hex("#ff000080").unwrap();
        assert_eq!(transparent_red.red(), 255);
        assert_eq!(transparent_red.alpha(), 128);
        assert!((Color::rgb(0x000000).contrast_ratio(Color::rgb(0xffffff)) - 21.0).abs() < 0.001);
    }

    #[test]
    fn all_upstream_theme_exports_have_the_same_token_contract() {
        let reference: Vec<_> = upstream::tokens_for(UpstreamTheme::WebLight)
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(reference.len(), 459);
        for theme in UPSTREAM_THEMES {
            let names: Vec<_> = upstream::tokens_for(theme)
                .iter()
                .map(|(name, _)| *name)
                .collect();
            assert_eq!(names, reference, "token contract differs for {theme:?}");
        }
        assert_eq!(
            upstream::value(UpstreamTheme::TeamsLightV21, "colorBrandBackground"),
            Some("#654cf5")
        );
    }

    #[test]
    fn resolver_produces_all_six_shared_theme_profiles() {
        for id in ThemeId::ALL {
            let theme = ThemeResolver.resolve(id);
            assert_eq!(theme.id, id);
            assert_ne!(theme.colors.foreground1, Color::TRANSPARENT);
            assert_ne!(theme.colors.background1, Color::TRANSPARENT);
        }

        let light = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let dark = ThemeResolver.resolve(ThemeId::FluentDefaultDark);
        let classic = ThemeResolver.resolve(ThemeId::Classic);
        assert_eq!(light.colors.background1, Color::rgb(0xffffff));
        assert_eq!(dark.colors.background1, Color::rgb(0x292929));
        assert_eq!(classic.colors.background1, Color::rgb(0xf3f3f3));
    }

    #[test]
    fn typed_overrides_apply_to_a_resolved_snapshot() {
        let custom_brand = Color::rgb(0x663399);
        let theme = ThemeResolver.resolve_with(
            ThemeId::FluentDefaultLight,
            ThemeOverrides {
                brand_background: Some(custom_brand),
                ..Default::default()
            },
        );
        assert_eq!(theme.colors.brand_background, custom_brand);
    }

    #[test]
    fn storybook_component_inventory_is_complete_for_the_pinned_catalog() {
        assert_eq!(storybook::STORYBOOK_COMPONENT_COUNT, 68);
        assert_eq!(storybook::STORYBOOK_STORY_COUNT, 638);
        assert_eq!(storybook::STORYBOOK_COMPONENTS.len(), 68);
        assert!(
            storybook::find_component("Components/Combobox")
                .unwrap()
                .story_names
                .contains(&"Filtering")
        );
    }

    #[test]
    fn selection_model_skips_disabled_items_and_wraps_roving_focus() {
        use components::behavior::{
            InteractionKey as Key, Orientation, SelectionMode, SelectionModel,
        };
        let mut model = SelectionModel::new([true, false, true], SelectionMode::Single)
            .orientation(Orientation::Vertical)
            .select_on_focus(true);
        let _ = model.handle_key(Key::ArrowDown);
        assert_eq!(model.active(), Some(2));
        assert_eq!(model.selected(), vec![2]);
        let _ = model.handle_key(Key::ArrowDown);
        assert_eq!(model.active(), Some(0));
        assert_eq!(model.selected(), vec![0]);
        assert!(
            model
                .handle_key(Key::Enter)
                .contains(&components::behavior::BehaviorAction::Activated(0))
        );
    }

    #[test]
    fn checkbox_model_toggles_and_respects_disabled_and_read_only() {
        use components::behavior::{CheckModel, CheckState, InteractionKey as Key};
        let mut check = CheckModel::new(CheckState::Mixed);
        assert_eq!(check.handle_key(Key::Space), Some(CheckState::Checked));
        check.disabled = true;
        assert_eq!(check.activate(), None);
        check.disabled = false;
        check.read_only = true;
        assert_eq!(check.activate(), None);
    }

    #[test]
    fn combobox_filters_commits_and_supports_freeform() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let options = vec![
            ComboOption {
                value: "a".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "b".into(),
                label: "Beta".into(),
                disabled: true,
                group: None,
            },
            ComboOption {
                value: "c".into(),
                label: "Charlie".into(),
                disabled: false,
                group: None,
            },
        ];
        let mut model = ComboBoxModel::new(options).freeform(true);
        let _ = model.input("c");
        assert_eq!(model.visible_indexes(), vec![2]);
        assert!(model.handle_key(Key::Enter).iter().any(|action| matches!(
            action,
            components::behavior::BehaviorAction::SelectionChanged(_)
        )));
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["c"]);
        let _ = model.input("unlisted");
        assert_eq!(model.active_index(), None);
        let freeform_actions = model.handle_key(Key::Enter);
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["unlisted"]);
        assert!(!model.is_open());
        assert!(
            freeform_actions.contains(&components::behavior::BehaviorAction::ValueChanged(
                "unlisted".into()
            ))
        );
    }

    #[test]
    fn combobox_selection_action_contains_option_data_for_on_option_select() {
        use components::behavior::{BehaviorAction, ComboBoxModel, ComboOption};
        let mut model = ComboBoxModel::new(vec![ComboOption {
            value: "green-id".into(),
            label: "Green".into(),
            disabled: false,
            group: None,
        }]);

        let actions = model.choose(0);
        assert!(actions.iter().any(|action| matches!(
            action,
            BehaviorAction::OptionSelected(selection)
                if selection.option_value.as_deref() == Some("green-id")
                    && selection.option_text.as_deref() == Some("Green")
                    && selection.selected_options == ["green-id"]
        )));
    }

    #[test]
    fn combobox_clear_and_nonmatching_input_emit_empty_option_select_payload() {
        use components::behavior::{BehaviorAction, ComboBoxModel, ComboOption};
        let mut model = ComboBoxModel::new(vec![ComboOption {
            value: "alpha".into(),
            label: "Alpha".into(),
            disabled: false,
            group: None,
        }]);
        model.set_selected_values(["alpha".into()]);

        let actions = model.edit_input("Zebra");

        assert!(actions.iter().any(|action| matches!(
            action,
            BehaviorAction::OptionSelected(selection)
                if selection.option_value.is_none()
                    && selection.option_text.is_none()
                    && selection.selected_options.is_empty()
        )));

        model.set_selected_values(["alpha".into()]);
        let clear_actions = model.clear_selection();
        assert!(clear_actions.iter().any(|action| matches!(
            action,
            BehaviorAction::OptionSelected(selection)
                if selection.option_value.is_none()
                    && selection.option_text.is_none()
                    && selection.selected_options.is_empty()
        )));
    }

    #[test]
    fn combobox_controlled_value_updates_do_not_reset_active_option() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let mut model = ComboBoxModel::new(vec![
            ComboOption {
                value: "alpha".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "beta".into(),
                label: "Beta".into(),
                disabled: false,
                group: None,
            },
        ]);
        model.open();
        model.handle_key(Key::ArrowDown);
        assert_eq!(model.active_index(), Some(1));

        model.set_value("Al");

        assert_eq!(model.active_index(), Some(1));
    }

    #[test]
    fn combobox_default_value_precedes_default_selection_in_any_builder_order() {
        use components::{Combobox, behavior::ComboOption};
        let theme = ThemeResolver.resolve(ThemeId::FluentDefaultLight);
        let options = || {
            vec![ComboOption {
                value: "alpha".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            }]
        };

        let value_then_selection = Combobox::new("first", "Fruit", options(), theme)
            .default_value("draft")
            .default_selected_values(vec!["alpha".into()]);
        let selection_then_value = Combobox::new("second", "Fruit", options(), theme)
            .default_selected_values(vec!["alpha".into()])
            .default_value("draft");
        let controlled_then_defaults = Combobox::new("third", "Fruit", options(), theme)
            .value("controlled")
            .default_value("draft")
            .default_selected_values(vec!["alpha".into()]);
        let defaults_then_controlled = Combobox::new("fourth", "Fruit", options(), theme)
            .default_selected_values(vec!["alpha".into()])
            .default_value("draft")
            .value("controlled");

        assert_eq!(value_then_selection.model().query(), "draft");
        assert_eq!(selection_then_value.model().query(), "draft");
        assert_eq!(controlled_then_defaults.model().query(), "controlled");
        assert_eq!(defaults_then_controlled.model().query(), "controlled");
    }

    #[test]
    fn combobox_keeps_disabled_options_keyboard_reachable_but_unselectable() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let mut model = ComboBoxModel::new(vec![
            ComboOption {
                value: "a".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "b".into(),
                label: "Beta".into(),
                disabled: true,
                group: None,
            },
            ComboOption {
                value: "c".into(),
                label: "Charlie".into(),
                disabled: false,
                group: None,
            },
        ]);
        model.open();
        assert_eq!(model.active_index(), Some(0));
        model.handle_key(Key::ArrowDown);
        assert_eq!(model.active_index(), Some(1));
        assert!(model.handle_key(Key::Enter).is_empty());
        assert!(model.is_open());
        assert_eq!(model.selected().count(), 0);
    }

    #[test]
    fn combobox_multiselect_toggles_in_order_and_tab_commits_active_option() {
        use components::behavior::{
            BehaviorAction, ComboBoxModel, ComboOption, InteractionKey as Key,
        };
        let options = vec![
            ComboOption {
                value: "z".into(),
                label: "Zulu".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "a".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
        ];
        let mut multiple = ComboBoxModel::new(options.clone()).multiple(true);
        multiple.open();
        multiple.choose(1);
        multiple.choose(0);
        assert_eq!(multiple.selected().collect::<Vec<_>>(), vec!["a", "z"]);
        assert!(multiple.is_open());
        let actions = multiple.choose(1);
        assert_eq!(multiple.selected().collect::<Vec<_>>(), vec!["z"]);
        assert!(actions.contains(&BehaviorAction::SelectedOptionsChanged(vec!["z".into()])));

        let mut single = ComboBoxModel::new(options);
        single.open();
        single.handle_key(Key::ArrowDown);
        let actions = single.handle_key(Key::Tab);
        assert_eq!(single.selected().collect::<Vec<_>>(), vec!["a"]);
        assert!(!single.is_open());
        assert!(actions.contains(&BehaviorAction::OpenChanged(false)));
    }

    #[test]
    fn dropdown_typeahead_moves_the_active_option_without_editing_value() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let mut dropdown = ComboBoxModel::new(vec![
            ComboOption {
                value: "a".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "b".into(),
                label: "Beta".into(),
                disabled: false,
                group: None,
            },
        ])
        .editable(false)
        .filtering(false);
        dropdown.open();
        dropdown.handle_key(Key::Character('b'));
        assert_eq!(dropdown.active_index(), Some(1));
        assert!(dropdown.selected().next().is_none());
        assert!(dropdown.query().is_empty());
    }

    #[test]
    fn dropdown_repeated_typeahead_letter_cycles_matching_options() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let mut dropdown = ComboBoxModel::new(vec![
            ComboOption {
                value: "beta".into(),
                label: "Beta".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "bravo".into(),
                label: "Bravo".into(),
                disabled: false,
                group: None,
            },
        ])
        .editable(false)
        .filtering(false);
        dropdown.open();
        dropdown.handle_key(Key::Character('b'));
        assert_eq!(dropdown.active_index(), Some(0));
        dropdown.handle_key(Key::Character('b'));
        assert_eq!(dropdown.active_index(), Some(1));
    }

    #[test]
    fn combobox_only_clears_single_selection_when_input_has_no_match() {
        use components::behavior::{BehaviorAction, ComboBoxModel, ComboOption};
        let mut model = ComboBoxModel::new(vec![
            ComboOption {
                value: "alpha".into(),
                label: "Alpha".into(),
                disabled: false,
                group: None,
            },
            ComboOption {
                value: "beta".into(),
                label: "Beta".into(),
                disabled: false,
                group: None,
            },
        ]);
        model.set_selected_values(["alpha".into()]);
        model.input("Al");
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["alpha"]);
        let matching_other_option = model.input("B");
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["alpha"]);
        assert!(
            !matching_other_option
                .iter()
                .any(|action| matches!(action, BehaviorAction::OptionSelected(_)))
        );
        model.input("Z");
        assert!(model.selected().next().is_none());
    }

    #[test]
    fn combobox_input_blur_keeps_open_popup_and_collapsed_blur_commits_exact_match() {
        use components::behavior::{ComboBoxModel, ComboOption};
        let mut model = ComboBoxModel::new(vec![ComboOption {
            value: "alpha".into(),
            label: "Alpha".into(),
            disabled: false,
            group: None,
        }]);

        model.open();
        model.edit_input("Alpha");
        assert!(model.blur_input().is_empty());
        assert!(model.is_open());

        model.blur();
        assert!(!model.is_open());
        model.edit_input("alpha");
        model.blur_input();
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["alpha"]);
        assert!(model.query().is_empty());
    }

    #[test]
    fn freeform_commit_does_not_choose_first_option_when_filtering_is_disabled() {
        use components::behavior::{ComboBoxModel, ComboOption, InteractionKey as Key};
        let mut model = ComboBoxModel::new(vec![ComboOption {
            value: "alpha".into(),
            label: "Alpha".into(),
            disabled: false,
            group: None,
        }])
        .freeform(true)
        .filtering(false);
        model.input("custom");
        assert_eq!(model.active_index(), None);
        model.handle_key(Key::Enter);
        assert_eq!(model.selected().collect::<Vec<_>>(), vec!["custom"]);
    }

    #[test]
    fn numeric_controls_clamp_and_obey_orientation_and_read_only() {
        use components::behavior::{InteractionKey as Key, NumericControlModel};
        let mut slider = NumericControlModel::new(9.0, 0.0, 10.0, 2.0);
        assert_eq!(slider.handle_key(Key::ArrowRight), Some(10.0));
        assert_eq!(slider.handle_key(Key::ArrowRight), None);
        slider.vertical = true;
        assert_eq!(slider.handle_key(Key::ArrowDown), None);
        assert_eq!(slider.handle_key(Key::ArrowUp), Some(8.0));
        slider.read_only = true;
        assert_eq!(slider.handle_key(Key::Home), None);
    }

    #[test]
    fn overlays_respect_escape_policy_and_restore_focus_after_dismissal() {
        use components::behavior::{
            BehaviorAction, InteractionKey as Key, OverlayKind, OverlayModel,
        };
        let mut overlay = OverlayModel::new(OverlayKind::Dialog);
        overlay.show();
        overlay.prevent_close = true;
        assert!(overlay.handle_key(Key::Escape).is_empty());
        overlay.prevent_close = false;
        let actions = overlay.handle_key(Key::Escape);
        assert!(!overlay.open);
        assert!(actions.contains(&BehaviorAction::FocusReturned));
    }

    #[test]
    fn accordion_obeys_multiple_collapsible_and_navigation_contracts() {
        use components::behavior::{AccordionNavigation, DisclosureModel, InteractionKey as Key};

        let mut single = DisclosureModel::new(3, false);
        single.toggle(0);
        single.toggle(0);
        assert_eq!(single.open_items(), vec![0]);
        single.toggle(1);
        assert_eq!(single.open_items(), vec![1]);
        assert!(single.handle_key(Key::ArrowDown).is_empty());

        let mut multi = DisclosureModel::new(3, true);
        multi.set_open_items([0, 1]);
        multi.toggle(0);
        assert_eq!(multi.open_items(), vec![1]);
        multi.toggle(1);
        assert_eq!(multi.open_items(), vec![1]);
        multi = multi.collapsible(true);
        multi.toggle(1);
        assert!(multi.open_items().is_empty());

        let mut linear =
            DisclosureModel::new(3, false).navigation(Some(AccordionNavigation::Linear));
        linear.set_active(2);
        assert!(linear.handle_key(Key::ArrowDown).is_empty());
        assert_eq!(linear.active(), Some(2));
        linear = linear.navigation(Some(AccordionNavigation::Circular));
        linear.handle_key(Key::ArrowDown);
        assert_eq!(linear.active(), Some(0));
    }

    #[test]
    fn toast_timeout_pauses_and_carousel_respects_reduced_motion() {
        use components::behavior::{CarouselModel, ToastIntent, ToastLifecycle};
        let mut toast = ToastLifecycle::new(ToastIntent::Warning, Some(500));
        toast.pause_hover(true);
        assert!(!toast.advance(700));
        toast.pause_hover(false);
        assert!(toast.advance(500));

        let mut carousel = CarouselModel::new(3);
        carousel.autoplay = true;
        carousel.reduced_motion = true;
        assert!(!carousel.advance_autoplay());
        assert!(carousel.next());
        assert_eq!(carousel.active, 1);
    }

    #[test]
    fn tree_navigation_expands_collapses_and_moves_to_parent() {
        use components::behavior::{InteractionKey as Key, TreeModel, TreeNode};
        let mut tree = TreeModel::new(
            vec![
                TreeNode {
                    id: "root".into(),
                    parent: None,
                    disabled: false,
                    expandable: true,
                },
                TreeNode {
                    id: "child".into(),
                    parent: Some("root".into()),
                    disabled: false,
                    expandable: false,
                },
                TreeNode {
                    id: "other".into(),
                    parent: None,
                    disabled: false,
                    expandable: false,
                },
            ],
            false,
        );
        assert_eq!(tree.visible_ids(), vec!["root", "other"]);
        assert!(tree.handle_key(Key::ArrowRight));
        assert_eq!(tree.visible_ids(), vec!["root", "child", "other"]);
        assert!(tree.handle_key(Key::ArrowRight));
        assert_eq!(tree.active(), Some("child"));
        assert!(tree.handle_key(Key::ArrowLeft));
        assert_eq!(tree.active(), Some("root"));
        assert!(tree.handle_key(Key::ArrowLeft));
        assert_eq!(tree.visible_ids(), vec!["root", "other"]);
    }

    #[test]
    fn every_catalog_component_has_a_contract_and_behavior_profile() {
        use components::behavior::BehaviorProfile;
        assert_eq!(
            components::ComponentKind::ALL.len(),
            storybook::STORYBOOK_COMPONENT_COUNT
        );
        for kind in components::ComponentKind::ALL {
            let contract = kind.contract();
            assert_eq!(contract.title, kind.storybook_title());
            assert!(
                !contract.story_names.is_empty(),
                "{} has no imported stories",
                contract.title
            );
            assert!(!kind.behavior_profiles().is_empty());
            let _profile = kind.behavior_profile();
        }
        assert_eq!(
            components::Combobox::KIND,
            components::ComponentKind::Combobox
        );
        assert_eq!(components::Badge::KIND, components::ComponentKind::Badge);
        assert_eq!(
            components::Divider::KIND,
            components::ComponentKind::Divider
        );
        assert_eq!(
            components::ComponentKind::Combobox.behavior_profiles(),
            &[
                BehaviorProfile::TextInput,
                BehaviorProfile::ComboBox,
                BehaviorProfile::Selection,
            ]
        );
    }

    #[test]
    fn text_input_enforces_editing_policy_and_character_limit() {
        use components::behavior::{BehaviorAction, InteractionKey as Key, TextInputModel};
        let mut input = TextInputModel::new("hi");
        input.max_length = Some(3);
        assert_eq!(
            input.handle_key(Key::Character('!')),
            vec![BehaviorAction::ValueChanged("hi!".into())]
        );
        assert!(input.handle_key(Key::Character('?')).is_empty());
        input.read_only = true;
        assert!(input.clear().is_none());
        assert_eq!(input.value(), "hi!");
    }

    #[test]
    fn rating_respects_step_bounds_and_keyboard_navigation() {
        use components::behavior::{InteractionKey as Key, RatingModel};
        let mut rating = RatingModel::new(2.0, 5.0, 0.5);
        assert_eq!(rating.handle_key(Key::ArrowRight), Some(2.5));
        assert_eq!(rating.handle_key(Key::End), Some(5.0));
        assert_eq!(rating.handle_key(Key::ArrowRight), None);
        rating.read_only = true;
        assert_eq!(rating.handle_key(Key::Home), None);
    }
}
