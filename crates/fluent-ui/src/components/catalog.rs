//! Native component types aligned to the pinned Storybook inventory.

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/generated/component_kinds.rs"
));

impl ComponentKind {
    pub fn contract(self) -> &'static crate::storybook::StorybookComponent {
        crate::storybook::find_component(self.storybook_title())
            .expect("generated component kind must exist in the imported Storybook catalog")
    }
}
