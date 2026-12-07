fn main() {
    cxx_qt_build::CxxQtBuilder::new()
        .cpp_file("src/CodeSyntaxHighlighter.hpp")
        .cpp_file("src/CodeSyntaxHighlighter.cpp")
        .qt_module("Gui")
        .qt_module("Qml")
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .qt_module("Pdf")
        .qt_module("Multimedia")
        .build();
}
