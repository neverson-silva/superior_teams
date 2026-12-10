fn main() {
    use cxx_qt_build::{CxxQtBuilder, QmlModule};

    CxxQtBuilder::new_qml_module(QmlModule::new("Superior.Teams.Backend").version(1, 0))
        .file("src/app_backend.rs")
        .cpp_file("src/native/CodeSyntaxHighlighter.hpp")
        .cpp_file("src/native/CodeSyntaxHighlighter.cpp")
        .cpp_file("src/native/webengine_init.cpp")
        .cpp_file("src/native/MeetingScreenVideoOutput.hpp")
        .cpp_file("src/native/MeetingScreenVideoOutput.cpp")
        .qt_module("Gui")
        .qt_module("Qml")
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .qt_module("Pdf")
        .qt_module("Multimedia")
        .qt_module("WebEngineQuick")
        .build();
}
