#include "AppSettings.h"

#include <QFile>
#include <QSettings>

using namespace Qt::StringLiterals;

static const qsizetype RECENT = 8;

AppSettings AppSettings::load()
{
    const QSettings store;
    AppSettings settings;
    settings.listeners = store.value(u"proxy/listeners"_s, settings.listeners).toStringList();
    settings.passthrough = store.value(u"proxy/passthrough"_s).toStringList();
    settings.http2 = store.value(u"proxy/http2"_s, true).toBool();
    settings.upstream.on = store.value(u"upstream/on"_s).toBool();
    settings.upstream.socks = store.value(u"upstream/socks"_s).toBool();
    settings.upstream.host = store.value(u"upstream/host"_s).toString();
    settings.upstream.port = quint16(store.value(u"upstream/port"_s, settings.upstream.port).toUInt());
    settings.upstream.user = store.value(u"upstream/user"_s).toString();
    settings.upstream.password = store.value(u"upstream/password"_s).toString();
    settings.upstream.except = store.value(u"upstream/except"_s).toStringList();
    settings.ai.on = store.value(u"ai/on"_s).toBool();
    settings.ai.port = quint16(store.value(u"ai/port"_s, settings.ai.port).toUInt());
    settings.ai.token = store.value(u"ai/token"_s).toString();
    settings.ai.send = store.value(u"ai/send"_s).toBool();
    settings.ai.hideSecrets = store.value(u"ai/hideSecrets"_s, true).toBool();
    settings.bodyLimitMb = std::clamp(store.value(u"storage/bodyLimitMb"_s, settings.bodyLimitMb).toInt(), 1, 900);
    settings.browser = store.value(u"browser/path"_s).toString();
    settings.recentProjects = store.value(u"projects/recent"_s).toStringList();
    return settings;
}

static void keepPrivate(const QSettings &store);

void AppSettings::save() const
{
    QSettings store;
    store.setValue(u"proxy/listeners"_s, listeners);
    store.setValue(u"proxy/passthrough"_s, passthrough);
    store.setValue(u"proxy/http2"_s, http2);
    store.setValue(u"upstream/on"_s, upstream.on);
    store.setValue(u"upstream/socks"_s, upstream.socks);
    store.setValue(u"upstream/host"_s, upstream.host);
    store.setValue(u"upstream/port"_s, upstream.port);
    store.setValue(u"upstream/user"_s, upstream.user);
    store.setValue(u"upstream/password"_s, upstream.password);
    store.setValue(u"upstream/except"_s, upstream.except);
    store.setValue(u"ai/on"_s, ai.on);
    store.setValue(u"ai/port"_s, ai.port);
    store.setValue(u"ai/token"_s, ai.token);
    store.setValue(u"ai/send"_s, ai.send);
    store.setValue(u"ai/hideSecrets"_s, ai.hideSecrets);
    store.setValue(u"storage/bodyLimitMb"_s, bodyLimitMb);
    store.setValue(u"browser/path"_s, browser);
    store.setValue(u"projects/recent"_s, recentProjects);
    store.sync();
    keepPrivate(store);
}

// There are passwords in it.
static void keepPrivate(const QSettings &store)
{
#ifdef Q_OS_UNIX
    QFile::setPermissions(store.fileName(), QFile::ReadOwner | QFile::WriteOwner);
#else
    Q_UNUSED(store)
#endif
}

void AppSettings::addRecent(const QString &path)
{
    recentProjects.removeAll(path);
    recentProjects.prepend(path);
    recentProjects.resize(std::min(recentProjects.size(), RECENT));
}
