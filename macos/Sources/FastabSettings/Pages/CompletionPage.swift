import SettingsCore
import SwiftUI

struct CompletionPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        TileSection(model.text("Trigger & Suggestions", "触发与建议")) {
            TileGrid {
                GridRow {
                    ToggleTile(
                        (.tab, .blue), model.text("Only After Tab", "按 Tab 后显示建议"),
                        model.text("Stay hidden until Tab is pressed", "按下 Tab 之前不弹出"),
                        isOn: model.toggle("autocomplete.onlyShowOnTab"))
                    ToggleTile(
                        (.fuzzy, .green), model.text("Fuzzy Matching", "模糊匹配"),
                        model.text("Match close sequences, not only prefixes", "匹配相近字符序列，而非仅匹配前缀"),
                        isOn: model.toggle("autocomplete.fuzzySearch"))
                }
                GridRow {
                    ToggleTile(
                        (.terminal, .indigo), model.text("Suggest Command Names", "输入时提示命令名"),
                        isOn: model.toggle("autocomplete.firstTokenCompletion"))
                    ChoiceTile(
                        (.sort, .orange), model.text("Sort Order", "排序方式"),
                        choices: [
                            Choice(id: "default", label: model.text("By Relevance", "按相关性")),
                            Choice(id: "alphabetical", label: model.text("Alphabetical", "按字母顺序")),
                        ], selection: model.choice("autocomplete.sortMethod"))
                }
            }
        }
        TileSection(model.text("Keyboard & Insertion", "键盘与插入")) {
            TileGrid {
                GridRow {
                    ToggleTile(
                        (.arrowUp, .teal), model.text("Up Arrow for History", "上方向键浏览历史"),
                        isOn: model.toggle("autocomplete.navigateToHistory"))
                    ToggleTile(
                        (.space, .blue), model.text("Insert Trailing Space", "自动插入尾随空格"),
                        isOn: model.toggle("autocomplete.insertSpaceAutomatically"))
                }
            }
            runTile
        }
        TileSection(model.text("History", "历史记录")) {
            TileGrid {
                GridRow {
                    ChoiceTile(
                        (.clock, .green), model.text("History Mode", "历史记录模式"),
                        choices: [
                            Choice(id: "show", label: model.text("With Completions", "与补全一起显示")),
                            Choice(id: "history_only", label: model.text("History Only", "仅显示历史")),
                            Choice(id: "off", label: model.text("Off", "关闭")),
                        ], selection: model.choice("beta.history.mode"))
                    ToggleTile(
                        (.layers, .indigo), model.text("Merge All Shells", "合并所有 Shell"),
                        model.text("bash, zsh and fish history", "包含 bash、zsh、fish 的历史记录"),
                        isOn: model.toggle("beta.history.allShells"))
                }
            }
        }
    }

    /// The two options mean nothing without the first switch, so they share its
    /// card.
    private var runTile: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                IconTile(symbol: .bolt, color: .orange, side: 28)
                Text(model.text("Show Immediately Execute", "显示立即执行"))
                    .font(.system(size: 13, weight: .medium))
                Spacer()
                Toggle(
                    model.text("Show Immediately Execute", "显示立即执行"),
                    isOn: model.toggle("autocomplete.hideAutoExecuteSuggestion", inverted: true)
                )
                .labelsHidden()
                .toggleStyle(.switch)
                .controlSize(.small)
            }
            HStack(spacing: 24) {
                Toggle(
                    model.text("Pin after a trailing space", "空格结尾时置顶"),
                    isOn: model.toggle("autocomplete.immediatelyExecuteAfterSpace"))
                Toggle(
                    model.text("Include dangerous commands", "包含危险命令"),
                    isOn: model.toggle("autocomplete.immediatelyRunDangerousCommands"))
            }
            .toggleStyle(.checkbox)
            .font(.system(size: 12))
            .padding(.leading, 38)
            .inactive(model.bool("autocomplete.hideAutoExecuteSuggestion"))
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .cardBackground()
    }
}

extension View {
    /// Settings that matter only while another setting is on stay visible, quieter
    /// and out of reach.
    func inactive(_ inactive: Bool) -> some View {
        disabled(inactive).opacity(inactive ? 0.4 : 1)
    }
}
