// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// One settings row: title, one-line description, an optional warning/hint/
// error line and the kind delegate. The row is a flat stock list row
// (108 px, divider under it), not a card. The delegate contract is `row`,
// `control`, `value`, `busy` and `verbLabel`; every assignment is
// guarded because a delegate declares only the properties its kind needs.
import QtQuick 2.0
import "."
import "../../common"

Item {
    id: root
    height: 108 + (extraText.length > 0 ? 33 : 0)
          + (metaLineCount > 0 ? metaHeight + 12 : 0)
    objectName: control ? "tweaksRow-" + control.id : "tweaksRow"
    // A pending apply disables the delegate and dims the whole row (stock
    // disable dim), so a second tap cannot queue a duplicate write.
    opacity: busy || locked ? 0.4 : 1

    signal valueEdited(var value)
    signal pickerRequested()
    signal actionRequested()

    property var control: null
    property var value: undefined
    property var busy: false
    // Service lock: every delegate is disabled while the core is unavailable.
    property bool locked: false
    property string rowError: ""
    property string hint: ""
    property string verbLabel: ""
    // Optional multi-line runtime metadata from the core (e.g. DLT context
    // details and log footprint). Rendered under the hint/error line.
    property string meta: ""
    // Runtime option list resolved by the page (dynamic options for DLT
    // contexts, or static descriptor options); select delegates label the
    // current value from this list.
    property var optionList: null
    // Kept so the page can read the edited value without touching the
    // injected signal parameter (Qt 5.4 cannot declare handler parameters).
    property var editedValue: undefined

    readonly property bool available: hint.length === 0
    readonly property bool delegateEnabled: available && !busy && !locked
    readonly property string dangerNote: control && control.danger
                                         && control.confirm
                                         ? TweaksText.tr("Warning — ") + control.confirm : ""
    readonly property string extraText: rowError.length > 0 ? rowError
                                        : (hint.length > 0 ? hint : dangerNote)
    readonly property int metaLineCount: {
        if (meta.length === 0) return 0
        var lines = meta.split("\n")
        var perLine = Math.max(20, Math.floor((width - 66) / 12))
        var total = 0
        for (var i = 0; i < lines.length; i++)
            total += Math.max(1, Math.ceil(lines[i].length / perLine))
        return Math.min(6, total)
    }
    readonly property int metaHeight: metaLineCount > 0 ? metaLineCount * 28 : 0
    // Errors and the standing danger note are red; an availability hint is
    // secondary text, not an accent link the user might try to tap.
    readonly property color extraColor: rowError.length > 0 || hint.length === 0
                                        ? ConstantModel.NMODE_COLOR_SPORT
                                        : HomeThemeHelper.normalContentTextColor
    readonly property int trailingWidth: widthForKind(control ? control.kind : "")
    readonly property int textWidth: Math.max(0, width - 33 - 33
                                                 - trailingWidth - 24)
    readonly property bool hasDescription: control !== null
                                           && control.description !== undefined
                                           && control.description.length > 0
    readonly property string delegateSource: sourceForKind(control ? control.kind : "")

    function widthForKind(kind) {
        if (kind === "toggle") return 108
        if (kind === "slider") return 300
        if (kind === "select") return 300
        if (kind === "timezone") return 340
        if (kind === "action") return 220
        // Unknown kinds get a little more room for the visible fallback.
        return 280
    }

    function sourceForKind(kind) {
        if (kind === "toggle") return "controls/Toggle.qml"
        if (kind === "slider") return "controls/Slider.qml"
        if (kind === "select") return "controls/Select.qml"
        if (kind === "timezone") return "controls/Timezone.qml"
        if (kind === "action") return "controls/Action.qml"
        return ""
    }

    function commit(candidate) {
        editedValue = candidate
        valueEdited(candidate)
    }

    function requestPicker() { pickerRequested() }
    function requestAction() { actionRequested() }

    Q_ThemeImage {
        anchors.bottom: parent.bottom
        x: 33
        width: parent.width - 66
        height: 2
        themeSource: defineModel.co_bg_list_line_m
        fillMode: Image.TileHorizontally
    }

    QText {
        id: rowTitle
        objectName: "tweaksRowTitle"
        x: 33
        y: root.hasDescription ? 10 : (108 - rowTitle.height) / 2
        width: root.textWidth
        text: root.control ? root.control.title : ""
        font.pixelSize: ConstantModel.FONT_SIZE_39
        color: HomeThemeHelper.normalTextColor
        elide: Text.ElideRight
    }

    QText {
        id: rowDescription
        objectName: "tweaksRowDescription"
        x: 33
        y: 60
        width: root.textWidth
        height: visible ? 33 : 0
        visible: root.hasDescription
        text: root.hasDescription ? root.control.description : ""
        font.pixelSize: ConstantModel.FONT_SIZE_33
        color: HomeThemeHelper.normalContentTextColor
        elide: Text.ElideRight
    }

    QText {
        id: extraLine
        objectName: "tweaksRowState"
        x: 33
        y: 102
        width: parent.width - 66
        height: visible ? 30 : 0
        visible: root.extraText.length > 0
        text: root.extraText
        font.pixelSize: ConstantModel.FONT_SIZE_24
        color: root.extraColor
        elide: Text.ElideRight
        Accessible.description: text
    }

    QText {
        id: metaLine
        objectName: "tweaksRowMeta"
        x: 33
        y: extraLine.visible ? 136 : 102
        width: parent.width - 66
        height: root.metaHeight
        visible: root.meta.length > 0
        text: root.meta
        font.pixelSize: ConstantModel.FONT_SIZE_24
        color: HomeThemeHelper.normalContentTextColor
        wrapMode: Text.WordWrap
        lineHeightMode: Text.FixedHeight
        lineHeight: 28
        maximumLineCount: root.metaLineCount > 0 ? root.metaLineCount : 1
        elide: Text.ElideRight
        clip: true
        Accessible.description: text
    }

    QText {
        id: unsupported
        objectName: "tweaksRowUnsupported"
        x: controlLoader.x
        width: controlLoader.width
        height: visible ? 30 : 0
        anchors.verticalCenter: parent.verticalCenter
        visible: root.control !== null && root.delegateSource === ""
        text: root.control ? TweaksText.tr("Unsupported: ") + root.control.kind : ""
        font.pixelSize: ConstantModel.FONT_SIZE_24
        color: HomeThemeHelper.disableTextColor
        horizontalAlignment: Text.AlignRight
        elide: Text.ElideRight
    }

    Loader {
        id: controlLoader
        objectName: "tweaksRowControl"
        x: root.width - 33 - root.trailingWidth
        width: root.trailingWidth
        height: item !== null ? item.height : 56
        y: (108 - height) / 2
        enabled: root.delegateEnabled
        opacity: root.delegateEnabled ? 1 : 0.4
        source: root.delegateSource

        onLoaded: {
            if (!item) return
            item.row = root
            if (item.value !== undefined && root.value !== undefined)
                item.value = root.value
            if (item.control !== undefined) item.control = root.control
            if (item.busy !== undefined) item.busy = root.busy
            if (item.verbLabel !== undefined) item.verbLabel = root.verbLabel
        }
    }

    onValueChanged: {
        if (!controlLoader.item) return
        if (controlLoader.item.value !== undefined && value !== undefined)
            controlLoader.item.value = value
    }

    onControlChanged: {
        if (!controlLoader.item) return
        if (controlLoader.item.value !== undefined && value !== undefined)
            controlLoader.item.value = value
        if (controlLoader.item.control !== undefined)
            controlLoader.item.control = control
        if (controlLoader.item.verbLabel !== undefined)
            controlLoader.item.verbLabel = verbLabel
    }

    onBusyChanged: {
        if (!controlLoader.item) return
        if (controlLoader.item.busy !== undefined)
            controlLoader.item.busy = busy
    }

    onVerbLabelChanged: {
        if (!controlLoader.item) return
        if (controlLoader.item.verbLabel !== undefined)
            controlLoader.item.verbLabel = verbLabel
    }
}
