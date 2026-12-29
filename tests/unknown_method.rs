//! Tests the error that `Method` returns for an unknown name.

use raden::UnknownMethod;

#[test]
fn unknown_method_explains_itself() {
    assert_eq!(UnknownMethod.to_string(), "unknown HTTP method");
}
