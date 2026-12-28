// azukari's approval window on Plasma. It is given names only, never a value, written by
// dialog.rs into this text where `request` is declared, and answers with one line on stderr:
// the request's own word, then what was released. Anything else (closed, killed, no answer
// in time) releases nothing. ask.js is the same window in GTK.

import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.kde.layershell as LayerShell

Kirigami.AbstractApplicationWindow {
    id: win

    readonly property var request: null // AZUKARI-REQUEST
    // One question may be about several folders, each with a tick.
    readonly property bool several: request.folders.length > 0
    // Ticked, and for a folder that is.
    readonly property int chosen: picked.filter((p, i) => p && (!several || request.folders.some((one, at) => places[at] && one.items.includes(i)))).length
    property int left: request.seconds
    property bool armed: false
    // What has a warning starts unticked.
    property var picked: request.items.map(item => item.warning === "")
    property var places: request.folders.map(() => true)
    property bool answered: false

    title: "azukari"
    width: Kirigami.Units.gridUnit * 36
    height: Math.min(Screen.height * 0.85, body.implicitHeight + Kirigami.Units.gridUnit * 2)
    visible: true

    // Above other windows: one opened from the background may otherwise stay behind them.
    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityExclusive
    LayerShell.Window.anchors: LayerShell.Window.AnchorNone
    LayerShell.Window.scope: "azukari"

    function answer(yes) {
        if (answered)
            return;
        answered = true;
        const ticked = ticks => yes ? ticks.map((p, i) => p ? i : -1).filter(i => i >= 0) : [];
        console.log(request.nonce + JSON.stringify({ release: ticked(picked), folders: ticked(places), lasts: lasts.choice }));
        Qt.exit(0);
    }

    onClosing: answer(false)

    Shortcut {
        sequences: ["Escape"]
        onActivated: win.answer(false)
    }

    // A click or a key meant for the window that was here a moment ago approves nothing.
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
                    elide: Text.ElideRight
                    text: win.request.heading
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    elide: Text.ElideMiddle
                    opacity: 0.7
                    visible: !win.several
                    text: win.request.folder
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
                spacing: 0

                Kirigami.Heading {
                    Layout.margins: Kirigami.Units.smallSpacing
                    visible: win.several
                    level: 4
                    text: win.request.words.folders
                }

                Repeater {
                    model: win.request.folders

                    QQC2.CheckDelegate {
                        id: place

                        required property var modelData
                        required property int index

                        Layout.fillWidth: true
                        checked: win.places[index]
                        Accessible.name: modelData.name
                        onToggled: {
                            const next = win.places.slice();
                            next[index] = checked;
                            win.places = next;
                        }

                        // Whole, as the command: two folders may differ in the middle.
                        contentItem: QQC2.Label {
                            rightPadding: place.indicator ? place.indicator.width + Kirigami.Units.largeSpacing : 0
                            textFormat: Text.PlainText
                            wrapMode: Text.WrapAnywhere
                            text: place.modelData.name
                        }
                    }
                }

                Kirigami.Heading {
                    Layout.margins: Kirigami.Units.smallSpacing
                    Layout.topMargin: Kirigami.Units.largeSpacing
                    visible: win.several
                    level: 4
                    text: win.request.words.secrets
                }

                Repeater {
                    model: win.request.items

                    QQC2.CheckDelegate {
                        id: row

                        required property var modelData
                        required property int index

                        Layout.fillWidth: true
                        checked: win.picked[index]
                        Accessible.name: modelData.name
                        onToggled: {
                            const next = win.picked.slice();
                            next[index] = checked;
                            win.picked = next;
                        }

                        contentItem: ColumnLayout {
                            spacing: 0
                            // The style draws the tick box over the content's right edge.
                            readonly property real tick: row.indicator ? row.indicator.width + Kirigami.Units.largeSpacing : 0

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                font.bold: true
                                text: row.modelData.name
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== ""
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                opacity: 0.75
                                text: row.modelData.about
                            }

                            // Whole, never cut: the end is where a bad command would hide. For
                            // a jail this is the program inside, and its options are below.
                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                font.family: "monospace"
                                opacity: 0.75
                                text: row.modelData.command
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== ""
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                opacity: 0.75
                                text: row.modelData.jail
                            }

                            QQC2.ToolButton {
                                id: options

                                visible: row.modelData.options !== ""
                                checkable: true
                                icon.name: checked ? "go-down-symbolic" : "go-next-symbolic"
                                text: row.modelData.count
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: options.checked
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                font.family: "monospace"
                                opacity: 0.75
                                text: row.modelData.options
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== ""
                                textFormat: Text.PlainText
                                wrapMode: Text.WrapAnywhere
                                opacity: 0.75
                                text: row.modelData.only
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== ""
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                opacity: 0.75
                                text: row.modelData.note
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== "" && !row.checked
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                text: row.modelData.without
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.rightMargin: parent.tick
                                visible: text !== ""
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                color: Kirigami.Theme.neutralTextColor
                                text: row.modelData.warning
                            }
                        }
                    }
                }
            }
        }

        Kirigami.Separator {
            Layout.fillWidth: true
        }

        RowLayout {
            id: lasts

            property string choice: "session"
            visible: win.request.can_last

            QQC2.Label {
                text: win.request.words.lasts
            }

            QQC2.RadioButton {
                text: win.request.words.session
                checked: true
                onToggled: lasts.choice = "session"
            }

            QQC2.RadioButton {
                text: win.request.words.once
                onToggled: lasts.choice = "once"
            }

            QQC2.RadioButton {
                text: win.request.words.hour
                onToggled: lasts.choice = "hour"
            }
        }

        RowLayout {
            QQC2.Label {
                Layout.fillWidth: true
                opacity: 0.7
                text: win.request.words.denied.replace("%1", win.left)
            }

            QQC2.Button {
                text: win.request.words.deny
                icon.name: "dialog-cancel"
                focus: true
                Component.onCompleted: forceActiveFocus()
                Keys.onReturnPressed: win.answer(false)
                Keys.onEnterPressed: win.answer(false)
                onClicked: win.answer(false)
            }

            QQC2.Button {
                text: win.chosen === 0 ? win.request.words.release : win.request.words.release_some.replace("%1", win.chosen)
                icon.name: "unlock"
                enabled: win.armed && win.chosen > 0
                onClicked: win.answer(true)
            }
        }
    }
}
