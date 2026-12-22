// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Bounded integer control: real track and thumb, snapped steps, enlarged
// +/- hit areas and a seconds label. The root is the stock QItem touch base;
// the +/- buttons are stock QHMI_ToggleButton slices, so press, beep and
// slide-off behave like the rest of the head unit.
import QtQuick 2.0
import "../../.."
import "../../../common"
import HMIEVENTS 1.0

QItem {
    id: root
    width: 300
    height: 108
    property var row: null
    property var control: null
    property int value: 0
    property bool busy: false
    property int dragValue: -1

    usingBeepSound: false
    enabled: !busy
    Accessible.role: Accessible.Slider
    Accessible.name: control ? control.title : ""

    readonly property int minimum: control && control.min !== undefined
                                   ? control.min : 0
    readonly property int maximum: control && control.max !== undefined
                                   ? control.max : 100
    readonly property int step: control && control.step ? control.step : 1
    readonly property int base: control && control.base !== undefined
                                ? control.base : minimum
    readonly property int displayValue: dragValue >= 0 ? dragValue : value

    function snapValue(candidate) {
        var count = Math.round((candidate - base) / step)
        var snapped = base + count * step
        if (snapped < minimum) snapped = minimum
        if (snapped > maximum) snapped = maximum
        return snapped
    }

    function formatValue(candidate) {
        if (control && control.unit === "ms")
            return (candidate / 1000).toFixed(1) + " s"
        if (control && control.unit === "s")
            return candidate + " s"
        return String(candidate) + (control && control.unit
                                    ? " " + control.unit : "")
    }

    function valueAtX(x) {
        if (track.width <= 0) return value
        var ratio = Math.max(0, Math.min(1, x / track.width))
        return snapValue(minimum + ratio * (maximum - minimum))
    }

    function commitValue(candidate) {
        if (row) row.commit(snapValue(candidate))
    }

    QText {
        id: valueLabel
        objectName: "tweaksSliderLabel"
        x: 64
        y: 6
        width: parent.width - 128
        text: root.formatValue(root.displayValue)
        font.pixelSize: ConstantModel.FONT_SIZE_33
        color: HomeThemeHelper.normalTextColor
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
    }

    QHMI_ToggleButton {
        id: minus
        objectName: "tweaksSliderMinus"
        x: 0
        y: 24
        width: 60
        height: 60
        label: "−"
        labelSize: ConstantModel.FONT_SIZE_39
        labelColor: HomeThemeHelper.normalTextColor
        enabled: !root.busy
        onBtnRelease: root.commitValue(root.value - root.step)
    }

    QHMI_ToggleButton {
        id: plus
        objectName: "tweaksSliderPlus"
        x: root.width - 60
        y: 24
        width: 60
        height: 60
        label: "+"
        labelSize: ConstantModel.FONT_SIZE_39
        labelColor: HomeThemeHelper.normalTextColor
        enabled: !root.busy
        onBtnRelease: root.commitValue(root.value + root.step)
    }

    Item {
        id: track
        objectName: "tweaksSliderTrack"
        x: 68
        y: 56
        width: root.width - 136
        height: 30

        Rectangle {
            id: rail
            x: 0
            y: 12
            width: parent.width
            height: 6
            color: HomeThemeHelper.disableTextColor
        }

        Rectangle {
            id: fill
            x: 0
            y: 12
            height: 6
            width: thumb.x + thumb.width / 2
            color: HomeThemeHelper.pressTextColor
        }

        Rectangle {
            id: thumb
            y: 2
            width: 16
            height: 26
            radius: 3
            color: HomeThemeHelper.normalTextColor
            x: Math.max(0, Math.min(parent.width - width,
                       (root.displayValue - root.minimum)
                       / Math.max(1, root.maximum - root.minimum)
                       * parent.width - width / 2))
        }

        MouseArea {
            id: trackArea
            anchors.fill: parent
            preventStealing: true
            enabled: !root.busy
            // `mouseX` keeps the handler free of the injected `mouse`
            // parameter, which Qt 6 deprecates and Qt 5.4 only provides by
            // injection.
            onPressed: root.dragValue = root.valueAtX(trackArea.mouseX)
            onPositionChanged: if (pressed) root.dragValue = root.valueAtX(trackArea.mouseX)
            onReleased: {
                var next = root.valueAtX(trackArea.mouseX)
                root.dragValue = -1
                root.commitValue(next)
                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
            }
            onCanceled: root.dragValue = -1
        }
    }
}
