//! Tests the error that `Method` returns for an invalid name.

use raden::InvalidMethod;

#[test]
fn invalid_method_explains_itself() {
    assert_eq!(InvalidMethod.to_string(), "invalid HTTP method");
}
