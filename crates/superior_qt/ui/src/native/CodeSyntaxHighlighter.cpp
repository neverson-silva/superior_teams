#include "CodeSyntaxHighlighter.hpp"

#include <QtQml/qqml.h>

extern "C" void register_superior_teams_native_types()
{
    qmlRegisterType<CodeSyntaxHighlighter>("SuperiorTeams.Native", 1, 0, "CodeSyntaxHighlighter");
}
