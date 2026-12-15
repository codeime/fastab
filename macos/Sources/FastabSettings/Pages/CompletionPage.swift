import SettingsCore
import SwiftUI

struct CompletionPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Section(model.text("Trigger & Suggestions", "触发与建议")) {
            Toggle(isOn: model.toggle("autocomplete.onlyShowOnTab")) {
                RowLabel(
                    symbol: .tab, color: .blue,
                    title: model.text("Show Suggestions After Tab", "按 Tab 后显示建议"))
            }
            Toggle(isOn: model.toggle("autocomplete.fuzzySearch")) {
                RowLabel(
                    symbol: .fuzzy, color: .green, title: model.text("Fuzzy Matching", "模糊匹配"),
                    detail: model.text(
                        "Match close character sequences instead of exact prefixes",
                        "匹配相近字符序列，而非仅匹配前缀"))
            }
            Toggle(isOn: model.toggle("autocomplete.firstTokenCompletion")) {
                RowLabel(
                    symbol: .terminal, color: .indigo,
                    title: model.text("Suggest Commands While Typing", "输入时提示命令名"))
            }
            ChoiceRow(
                key: "autocomplete.sortMethod",
                choices: [
                    Choice(id: "default", label: model.text("By Relevance", "按相关性")),
                    Choice(id: "alphabetical", label: model.text("Alphabetical", "按字母顺序")),
                ],
                label: RowLabel(symbol: .sort, color: .orange, title: model.text("Sort Order", "排序方式")))
        }
        Section(model.text("Keyboard & Insertion", "键盘与插入")) {
            Toggle(isOn: model.toggle("autocomplete.navigateToHistory")) {
                RowLabel(
                    symbol: .arrowUp, color: .teal,
                    title: model.text("Use Up Arrow for History", "使用上方向键浏览历史"))
            }
            Toggle(isOn: model.toggle("autocomplete.insertSpaceAutomatically")) {
                RowLabel(
                    symbol: .space, color: .blue,
                    title: model.text("Insert Trailing Space", "自动插入尾随空格"))
            }
            Toggle(isOn: model.toggle("autocomplete.hideAutoExecuteSuggestion", inverted: true)) {
                RowLabel(
                    symbol: .bolt, color: .orange,
                    title: model.text("Show Immediately Execute", "显示立即执行"))
            }
            Group {
                Toggle(isOn: model.toggle("autocomplete.immediatelyExecuteAfterSpace")) {
                    RowLabel(
                        symbol: .pin, color: .purple,
                        title: model.text("Pin After a Trailing Space", "空格结尾时置顶"))
                }
                Toggle(isOn: model.toggle("autocomplete.immediatelyRunDangerousCommands")) {
                    RowLabel(
                        symbol: .warning, color: .red,
                        title: model.text("Include Dangerous Commands", "包含危险命令"))
                }
            }
            .disabled(model.bool("autocomplete.hideAutoExecuteSuggestion"))
        }
        Section(model.text("History", "历史记录")) {
            ChoiceRow(
                key: "beta.history.mode",
                choices: [
                    Choice(id: "show", label: model.text("With Completions", "与补全一起显示")),
                    Choice(id: "history_only", label: model.text("History Only", "仅显示历史")),
                    Choice(id: "off", label: model.text("Off", "关闭")),
                ],
                label: RowLabel(symbol: .clock, color: .green, title: model.text("History Mode", "历史记录模式")))
            Toggle(isOn: model.toggle("beta.history.allShells")) {
                RowLabel(
                    symbol: .layers, color: .indigo, title: model.text("Merge All Shells", "合并所有 Shell"),
                    detail: model.text(
                        "Include history from bash, zsh, and fish", "包含 bash、zsh、fish 的历史记录"))
            }
        }
    }
}
