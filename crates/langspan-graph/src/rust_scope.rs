use crate::text;
use tree_sitter::Node;

pub(super) fn module_path<'a>(item: Node, source: &'a [u8]) -> Option<&'a str> {
    let mut previous = item.prev_named_sibling();
    while let Some(node) = previous {
        previous = node.prev_named_sibling();
        if matches!(node.kind(), "line_comment" | "block_comment") {
            continue;
        }
        if node.kind() != "attribute_item" {
            break;
        }
        let attr = node.named_child(0)?;
        if text(attr.named_child(0)?, source) == "path" {
            let value = attr.child_by_field_name("value")?;
            let content = value.named_child(0)?;
            return (content.kind() == "string_content" && value.named_child_count() == 1)
                .then(|| text(content, source));
        }
    }
    None
}
