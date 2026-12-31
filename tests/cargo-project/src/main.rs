fn main() {
    println!("{} {} {:?}", shout::shout!(hello), env!("FROM_BUILD_SCRIPT"), std::env::args().nth(1));
}

#[test]
fn passes() {
    assert_eq!(shout::shout!(a), "A");
}

#[test]
#[should_panic]
fn panics() {
    assert_eq!(shout::shout!(a), "a");
}
