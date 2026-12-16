import SettingsCore
import SwiftUI

/// In the order things happen: the list appears, a row is taken, history.
struct CompletionPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        RowCard {
            Row((.list, .blue), model.text("Show List", "弹出时机")) {
                Segments(
                    title: model.text("Show List", "弹出时机"),
                    choices: [
                        (false, model.text("While Typing", "输入时")), (true, model.text("After Tab", "按 Tab 后")),
                    ], selection: model.toggle("autocomplete.onlyShowOnTab"))
            }
            RowDivider()
            Row((.sort, .teal), model.text("Sort", "排序")) {
                Segments(
                    title: model.text("Sort", "排序"),
                    choices: [
                        ("default", model.text("By Relevance", "按相关性")),
                        ("alphabetical", model.text("Alphabetical", "按字母")),
                    ], selection: model.choice("autocomplete.sortMethod"))
            }
            RowDivider()
            SwitchRow(
                (.fuzzy, .purple), model.text("Fuzzy Matching", "模糊匹配"),
                model.text("chk also finds checkout", "输入 chk 也能找到 checkout"),
                isOn: model.toggle("autocomplete.fuzzySearch"))
            RowDivider()
            SwitchRow(
                (.terminal, .gray), model.text("Suggest Command Names", "提示命令名"),
                model.text("Also while the first word is typed", "输入第一个单词时也提示"),
                isOn: model.toggle("autocomplete.firstTokenCompletion"))
        }
        RowCard {
            SwitchRow(
                (.trailingSpace, .green), model.text("Add a Space After Accepting", "接受后补一个空格"),
                isOn: model.toggle("autocomplete.insertSpaceAutomatically"))
            RowDivider()
            SwitchRow(
                (.execute, .orange), model.text("Immediately Execute", "立即执行"),
                model.text("Lists a row that runs the command as typed", "在列表中加一行，选中后直接运行当前命令"),
                isOn: model.toggle("autocomplete.hideAutoExecuteSuggestion", inverted: true))
            // These two mean nothing without it.
            Group {
                RowDivider()
                SwitchRow(
                    (.first, .orange), model.text("First After a Trailing Space", "命令以空格结尾时置顶"),
                    isOn: model.toggle("autocomplete.immediatelyExecuteAfterSpace"))
                RowDivider()
                SwitchRow(
                    (.danger, .red), model.text("Include Dangerous Commands", "包括危险命令"),
                    model.text("Such as rm and kill; choosing one runs it", "例如 rm、kill，选中后会直接运行"),
                    isOn: model.toggle("autocomplete.immediatelyRunDangerousCommands"))
            }
            .inactive(model.bool("autocomplete.hideAutoExecuteSuggestion"))
        }
        RowCard {
            Row((.history, .blue), model.text("History", "历史命令")) {
                Segments(
                    title: model.text("History", "历史命令"),
                    choices: [
                        ("show", model.text("With Completions", "与补全混合")),
                        ("history_only", model.text("History Only", "只显示历史")),
                        ("off", model.text("Off", "关闭")),
                    ], selection: model.choice("beta.history.mode"))
            }
            RowDivider()
            SwitchRow(
                (.merge, .teal), model.text("All Shells", "合并各个 Shell"),
                model.text("Merges bash, zsh and fish history", "合并 bash、zsh 和 fish 的历史"),
                isOn: model.toggle("beta.history.allShells"))
            RowDivider()
            SwitchRow(
                (.upKey, .gray), model.text("Browse History with ↑", "按 ↑ 浏览历史"),
                isOn: model.toggle("autocomplete.navigateToHistory"))
        }
    }
}

extension View {
    /// Settings that matter only while another setting is on stay visible, quieter
    /// and out of reach.
    func inactive(_ inactive: Bool) -> some View {
        disabled(inactive).opacity(inactive ? 0.4 : 1)
    }
}
