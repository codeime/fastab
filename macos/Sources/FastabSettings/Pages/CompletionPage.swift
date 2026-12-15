import SettingsCore
import SwiftUI

struct CompletionPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Card(model.text("Trigger & Suggestions", "触发与建议")) {
            ToggleRow(
                (.tab, .blue), model.text("Show Suggestions After Tab", "按 Tab 后显示建议"),
                isOn: model.toggle("autocomplete.onlyShowOnTab"))
            ToggleRow(
                (.fuzzy, .green), model.text("Fuzzy Matching", "模糊匹配"),
                model.text(
                    "Match close character sequences instead of exact prefixes", "匹配相近字符序列，而非仅匹配前缀"),
                isOn: model.toggle("autocomplete.fuzzySearch"))
            ToggleRow(
                (.terminal, .indigo), model.text("Suggest Commands While Typing", "输入时提示命令名"),
                isOn: model.toggle("autocomplete.firstTokenCompletion"))
            ChoiceRow(
                (.sort, .orange), model.text("Sort Order", "排序方式"),
                choices: [
                    Choice(id: "default", label: model.text("By Relevance", "按相关性")),
                    Choice(id: "alphabetical", label: model.text("Alphabetical", "按字母顺序")),
                ], selection: model.choice("autocomplete.sortMethod"))
        }
        Card(model.text("Keyboard & Insertion", "键盘与插入")) {
            ToggleRow(
                (.arrowUp, .teal), model.text("Use Up Arrow for History", "使用上方向键浏览历史"),
                isOn: model.toggle("autocomplete.navigateToHistory"))
            ToggleRow(
                (.space, .blue), model.text("Insert Trailing Space", "自动插入尾随空格"),
                isOn: model.toggle("autocomplete.insertSpaceAutomatically"))
            ToggleRow(
                (.bolt, .orange), model.text("Show Immediately Execute", "显示立即执行"),
                isOn: model.toggle("autocomplete.hideAutoExecuteSuggestion", inverted: true))
            Group {
                ToggleRow(
                    (.pin, .purple), model.text("Pin After a Trailing Space", "空格结尾时置顶"),
                    isOn: model.toggle("autocomplete.immediatelyExecuteAfterSpace"))
                ToggleRow(
                    (.warning, .red), model.text("Include Dangerous Commands", "包含危险命令"),
                    isOn: model.toggle("autocomplete.immediatelyRunDangerousCommands"))
            }
            .inactive(model.bool("autocomplete.hideAutoExecuteSuggestion"))
        }
        Card(model.text("History", "历史记录")) {
            ChoiceRow(
                (.clock, .green), model.text("History Mode", "历史记录模式"),
                choices: [
                    Choice(id: "show", label: model.text("With Completions", "与补全一起显示")),
                    Choice(id: "history_only", label: model.text("History Only", "仅显示历史")),
                    Choice(id: "off", label: model.text("Off", "关闭")),
                ], selection: model.choice("beta.history.mode"))
            ToggleRow(
                (.layers, .indigo), model.text("Merge All Shells", "合并所有 Shell"),
                model.text("Include history from bash, zsh, and fish", "包含 bash、zsh、fish 的历史记录"),
                isOn: model.toggle("beta.history.allShells"))
        }
    }
}

extension View {
    /// Rows that matter only while another setting is on stay visible, quieter
    /// and out of reach.
    func inactive(_ inactive: Bool) -> some View {
        disabled(inactive).opacity(inactive ? 0.4 : 1)
    }
}
