#pragma once

#include "Types.h"

#include <QStringList>

// What belongs to the user and not to a project.
struct AppSettings
{
    QStringList listeners{QStringLiteral("127.0.0.1:8080")};
    QStringList passthrough; // hosts whose TLS is not opened
    bool http2 = true;
    UpstreamProxy upstream;
    AiAccess ai;
    int bodyLimitMb = 100;
    QString browser;         // the first that is found if empty
    QStringList recentProjects;

    static AppSettings load();
    void save() const;
    void addRecent(const QString &path);

    bool operator==(const AppSettings &) const = default;
};
