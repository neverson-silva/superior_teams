# Design Token Audit

## Scope

This first isolated crate establishes its source data and schema. It does not
claim a complete audit of every color and style in the Superior application.
The full legacy palette contains 427 named values per profile; only the roles
needed for the initial foundations and components have been mapped here.

## Sources in this crate

| Source | Representation | Use |
| --- | --- | --- |
| Fluent Web/Teams themes | Frozen package exports and generated lookups | Reference profiles and upstream inspection |
| Previous Superior product themes | Typed Rust palette constants | Product profiles and product-only roles |
| GPUI defaults | Not imported as design tokens | Native window/rendering behavior remains GPUI-owned |

## Semantic projection

The initial typed color schema includes neutral backgrounds and foregrounds,
strokes, focus stroke, brand colors, subtle interaction states, and status
foregrounds. Product roles include conversation surfaces and selection,
unread marker, message surfaces, meeting surface, and presence colors.

The projection is based on token intent. Equal hex values in different
upstream or product contexts remain separate fields when their semantics
differ. Product interaction roles that the previous palette did not name
individually use documented neighboring surface roles until a consumer audit
establishes better mappings.

## Remaining audit work

- Enumerate each application UI consumer and its current state/theme.
- Classify every legacy value as direct mapping, adapted mapping, product-only,
  obsolete, third-party, or unresolved.
- Include SVG and icon assets, inline literals, runtime transforms, and
  third-party defaults.
- Validate contrast and visual intent for each migrated consumer.

No existing application consumers were changed by this crate work.
