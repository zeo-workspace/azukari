// azukari's window for a change to what is stored, on Plasma. Written and answered as
// ask.qml is; closing it, or no answer in time, changes nothing.

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.kde.layershell as LayerShell

Kirigami.AbstractApplicationWindow {
    id: win

    readonly property var request: null // AZUKARI-REQUEST
    property int left: request.seconds
    property bool armed: false
    property bool answered: false

    title: "azukari"
    width: Kirigami.Units.gridUnit * 32
    height: Math.min(Screen.height * 0.85, body.implicitHeight + Kirigami.Units.gridUnit * 2)
    visible: true

    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityExclusive
    LayerShell.Window.anchors: LayerShell.Window.AnchorNone
    LayerShell.Window.scope: "azukari"

    function answer(yes) {
        if (answered)
            return;
        answered = true;
        console.log(request.nonce + JSON.stringify({ yes: yes }));
        Qt.exit(0);
    }

    onClosing: answer(false)

    Shortcut {
        sequences: ["Escape"]
        onActivated: win.answer(false)
    }

    // A click or a key meant for the window that was here a moment ago changes nothing.
    Timer {
        interval: 800
        running: true
        onTriggered: win.armed = true
    }

    Timer {
        interval: 1000
        repeat: true
        running: true
        onTriggered: {
            win.left -= 1;
            if (win.left <= 0)
                win.answer(false);
        }
    }

    ColumnLayout {
        id: body

        anchors.fill: parent
        anchors.margins: Kirigami.Units.gridUnit
        spacing: Kirigami.Units.largeSpacing

        RowLayout {
            spacing: Kirigami.Units.largeSpacing

            Kirigami.Icon {
                source: "lock"
                implicitWidth: Kirigami.Units.iconSizes.large
                implicitHeight: implicitWidth
            }

            ColumnLayout {
                spacing: 0

                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 2
                    textFormat: Text.PlainText
                    wrapMode: Text.WrapAnywhere
                    text: win.request.heading
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    opacity: 0.7
                    text: win.request.asked_by
                }
            }
        }

        QQC2.ScrollView {
            id: scroll

            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: rows.implicitHeight
            contentWidth: availableWidth

            ColumnLayout {
                id: rows

                width: scroll.availableWidth
                spacing: Kirigami.Units.smallSpacing

                Repeater {
                    model: win.request.lines

                    QQC2.Label {
                        required property string modelData

                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        text: modelData
                    }
                }
            }
        }

        RowLayout {
            QQC2.Label {
                Layout.fillWidth: true
                opacity: 0.7
                text: win.request.words.cancelled.replace("%1", win.left)
            }

            QQC2.Button {
                text: win.request.words.cancel
                icon.name: "dialog-cancel"
                focus: true
                Component.onCompleted: forceActiveFocus()
                Keys.onReturnPressed: win.answer(false)
                Keys.onEnterPressed: win.answer(false)
                onClicked: win.answer(false)
            }

            QQC2.Button {
                text: win.request.action
                enabled: win.armed
                onClicked: win.answer(true)
            }
        }
    }
}
