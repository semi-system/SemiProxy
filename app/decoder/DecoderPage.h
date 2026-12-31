#pragma once

#include "Types.h"

#include <QWidget>

#include <optional>

class HexView;
class MessageEditor;
class QLabel;
class QPushButton;
class QStackedWidget;
class QVBoxLayout;

// How the bytes of a block come from those of the block above it.
struct DecoderStep
{
    enum Kind { Decode, Encode, Hash };

    Kind kind = Decode;
    Codec codec = Codec::Url;
    QString hash;

    QString name() const;
    QByteArray apply(const QByteArray &bytes, QString *error) const;
};

// Some bytes, and what can be made of them.
class DecoderBlock : public QWidget
{
    Q_OBJECT

public:
    explicit DecoderBlock(const std::optional<DecoderStep> &step, QWidget *parent = nullptr);

    const std::optional<DecoderStep> &step() const { return m_step; }
    void setBytes(const QByteArray &bytes, const QString &problem = {});
    void replace(const QByteArray &bytes); // which can be undone
    QByteArray bytes() const;
    QString problemText() const;
    MessageEditor *editor() const { return m_editor; }

signals:
    void edited();
    void wanted(const DecoderStep &step);
    void guessWanted();

private:
    void showLength(qsizetype size);

    std::optional<DecoderStep> m_step;
    MessageEditor *m_editor;
    HexView *m_hex;
    QStackedWidget *m_stack;
    QPushButton *m_asHex;
    QLabel *m_problem, *m_length;
};

// Changes how something is written, step by step. Every step has a block, and whatever changes above goes down through all of them.
class DecoderPage : public QWidget
{
    Q_OBJECT

public:
    explicit DecoderPage(QWidget *parent = nullptr);

    void setInput(const QByteArray &bytes);
    void add(int after, const DecoderStep &step); // in place of everything below
    void guess(int after); // as long as there is something to guess
    const QList<DecoderBlock *> &blocks() const { return m_blocks; }

private:
    void cut(int from);
    void append(const std::optional<DecoderStep> &step);
    void update(int from);

    QVBoxLayout *m_column;
    QList<DecoderBlock *> m_blocks;
};
