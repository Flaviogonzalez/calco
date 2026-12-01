#[test]
fn readme_shows_the_basic_example() {
    let readme = include_str!("../README.md").replace("\r\n", "\n");
    let example = include_str!("../examples/basic.rs").replace("\r\n", "\n");
    assert!(readme.contains(example.trim_end()), "README.md must embed examples/basic.rs verbatim");
}
