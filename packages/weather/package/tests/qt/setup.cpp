/* SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors */
/* SPDX-License-Identifier: AGPL-3.0-only */
#include <QtQuickTest/quicktest.h>
#include <QQmlEngine>
#include <QQmlContext>
#include <qqml.h>

class Constants : public QObject {
    Q_OBJECT
    Q_PROPERTY(int FONT_SIZE_39 MEMBER f39 CONSTANT)
public:
    int f39 = 39;
};

class Define : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString home_bg_icon_p MEMBER pressed CONSTANT)
    Q_PROPERTY(QString home_bg_icon_n MEMBER normal CONSTANT)
public:
    QString pressed = "", normal = "";
};

class Handler : public QObject {
    Q_OBJECT
public slots:
    void qmlSendEvtKey(int) {}
};

class HmiEvents : public QObject {
    Q_OBJECT
public:
    enum Event { EVT_HOME_SOUND_BEEP_PLAY = 1 };
    Q_ENUM(Event)
};

class Setup : public QObject {
    Q_OBJECT
    Constants constants;
    Define define;
    Handler handler;
    HmiEvents hmi;
public slots:
    void qmlEngineAvailable(QQmlEngine *engine) {
        static bool registered = false;
        if (!registered) {
            qmlRegisterSingletonInstance("HMIEVENTS", 1, 0, "HMIEVENTS", &hmi);
            registered = true;
        }
        engine->rootContext()->setContextProperty("ConstantModel", &constants);
        engine->rootContext()->setContextProperty("defineModel", &define);
        engine->rootContext()->setContextProperty("QML_Handler", &handler);
        engine->rootContext()->setContextProperty("DEVICE_WIDTH", 1920);
        engine->rootContext()->setContextProperty("DEVICE_HEIGHT", 720);
    }
};
QUICK_TEST_MAIN_WITH_SETUP(weather_adapter, Setup)
#include "setup.moc"
