#pragma once

#include <QColor>
#include <QMetaObject>
#include <QQuickTextDocument>
#include <QSyntaxHighlighter>
#include <QTextCharFormat>
#include <QVector>

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <limits>

extern "C" void superior_teams_highlight_code(
    const char *code,
    std::size_t code_length,
    const char *language,
    void (*emit_run)(std::size_t, std::size_t, std::uint8_t, void *),
    void *user_data);

struct HighlightRun {
    int start;
    int length;
    std::uint8_t category;
};

class CodeSyntaxHighlighter : public QSyntaxHighlighter {
    Q_OBJECT
    Q_PROPERTY(QQuickTextDocument *document READ document WRITE setDocument NOTIFY documentChanged)
    Q_PROPERTY(QString language READ language WRITE setLanguage NOTIFY languageChanged)
    Q_PROPERTY(QColor textColor READ textColor WRITE setTextColor NOTIFY colorsChanged)
    Q_PROPERTY(QColor brandBrightColor READ brandBrightColor WRITE setBrandBrightColor NOTIFY colorsChanged)
    Q_PROPERTY(QColor goodColor READ goodColor WRITE setGoodColor NOTIFY colorsChanged)
    Q_PROPERTY(QColor warningColor READ warningColor WRITE setWarningColor NOTIFY colorsChanged)
    Q_PROPERTY(QColor mutedColor READ mutedColor WRITE setMutedColor NOTIFY colorsChanged)

public:
    explicit CodeSyntaxHighlighter(QObject *parent = nullptr)
        : QSyntaxHighlighter(parent) {}

    QQuickTextDocument *document() const { return m_document; }
    QString language() const { return m_language; }
    QColor textColor() const { return m_textColor; }
    QColor brandBrightColor() const { return m_brandBrightColor; }
    QColor goodColor() const { return m_goodColor; }
    QColor warningColor() const { return m_warningColor; }
    QColor mutedColor() const { return m_mutedColor; }

    void setDocument(QQuickTextDocument *document)
    {
        if (m_document == document)
            return;
        if (m_documentConnection)
            disconnect(m_documentConnection);
        m_document = document;
        auto *textDocument = document ? document->textDocument() : nullptr;
        QSyntaxHighlighter::setDocument(textDocument);
        if (textDocument) {
            m_documentConnection = connect(textDocument, &QTextDocument::contentsChange, this,
                                           [this, textDocument](int, int charsRemoved, int charsAdded) {
                if (charsRemoved == 0 && charsAdded == 0)
                    return;
                m_code = textDocument->toPlainText();
                rebuildRuns();
            });
            m_code = textDocument->toPlainText();
        } else {
            m_code.clear();
        }
        emit documentChanged();
        rebuildRuns();
    }

    void setLanguage(const QString &language)
    {
        if (m_language == language)
            return;
        m_language = language;
        emit languageChanged();
        rebuildRuns();
    }

    void setTextColor(const QColor &color) { if (m_textColor != color) { m_textColor = color; emit colorsChanged(); rehighlight(); } }
    void setBrandBrightColor(const QColor &color) { if (m_brandBrightColor != color) { m_brandBrightColor = color; emit colorsChanged(); rehighlight(); } }
    void setGoodColor(const QColor &color) { if (m_goodColor != color) { m_goodColor = color; emit colorsChanged(); rehighlight(); } }
    void setWarningColor(const QColor &color) { if (m_warningColor != color) { m_warningColor = color; emit colorsChanged(); rehighlight(); } }
    void setMutedColor(const QColor &color) { if (m_mutedColor != color) { m_mutedColor = color; emit colorsChanged(); rehighlight(); } }

signals:
    void documentChanged();
    void languageChanged();
    void colorsChanged();

protected:
    void highlightBlock(const QString &text) override
    {
        const int blockStart = currentBlock().position();
        const int blockEnd = blockStart + text.size();
        for (const auto &run : std::as_const(m_runs)) {
            if (run.start >= blockEnd)
                break;
            const int start = std::max(run.start, blockStart);
            const int end = std::min(run.start + run.length, blockEnd);
            if (end <= start)
                continue;

            QTextCharFormat format;
            switch (run.category) {
            case 1: format.setForeground(m_brandBrightColor); break;
            case 2: format.setForeground(m_textColor); format.setFontWeight(QFont::DemiBold); break;
            case 3: format.setForeground(m_goodColor); break;
            case 4: format.setForeground(m_warningColor); break;
            case 5: format.setForeground(m_mutedColor); break;
            case 6: format.setForeground(m_mutedColor); format.setFontItalic(true); break;
            default: continue;
            }
            setFormat(start - blockStart, end - start, format);
        }
    }

private:
    static void receiveRun(std::size_t start, std::size_t length, std::uint8_t category, void *userData)
    {
        auto *self = static_cast<CodeSyntaxHighlighter *>(userData);
        if (start > static_cast<std::size_t>(std::numeric_limits<int>::max()) ||
            length > static_cast<std::size_t>(std::numeric_limits<int>::max()))
            return;
        self->m_runs.append({static_cast<int>(start), static_cast<int>(length), category});
    }

    void rebuildRuns()
    {
        m_runs.clear();
        const QByteArray utf8 = m_code.toUtf8();
        const QByteArray language = m_language.toUtf8();
        superior_teams_highlight_code(utf8.constData(), static_cast<std::size_t>(utf8.size()),
                                      language.constData(), &CodeSyntaxHighlighter::receiveRun, this);
        std::sort(m_runs.begin(), m_runs.end(), [](const HighlightRun &left, const HighlightRun &right) {
            return left.start < right.start;
        });
        rehighlight();
    }

    QQuickTextDocument *m_document = nullptr;
    QMetaObject::Connection m_documentConnection;
    QString m_code;
    QString m_language;
    QColor m_textColor = QColor(QStringLiteral("#f5f5f5"));
    QColor m_brandBrightColor = QColor(QStringLiteral("#aeb0ff"));
    QColor m_goodColor = QColor(QStringLiteral("#6cc3a0"));
    QColor m_warningColor = QColor(QStringLiteral("#f0c879"));
    QColor m_mutedColor = QColor(QStringLiteral("#a8a8ad"));
    QVector<HighlightRun> m_runs;
};
