//! Versioned component/stories inventory imported from Fluent UI's official
//! Storybook. It is the versioned coverage inventory for native work; it does
//! not assert one-for-one implementation parity with every upstream story.

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/generated/storybook_catalog.rs"
));

pub fn find_component(title: &str) -> Option<&'static StorybookComponent> {
    STORYBOOK_COMPONENTS
        .iter()
        .find(|component| component.title == title)
}
