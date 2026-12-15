import SettingsCore
import SwiftUI

/// In the order things happen: the list appears, a row is taken, history.
struct CompletionPage: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        FormRow(model.text("Show List", "弹出时机")) {
            Segments(
                title: model.text("Show List", "弹出时机"),
                choices: [
                    (false, model.text("While Typing", "输入时")), (true, model.text("After Tab", "按 Tab 后")),
                ], selection: model.toggle("autocomplete.onlyShowOnTab"))
        }
        FormRow(model.text("Matching", "匹配")) {
            CheckRow(
                model.text("Fuzzy matching", "模糊匹配"),
                model.text("chk also finds checkout", "输入 chk 也能找到 checkout"),
                isOn: model.toggle("autocomplete.fuzzySearch"))
            CheckRow(
                model.text("Suggest command names too", "输入命令名时也提示"),
                isOn: model.toggle("autocomplete.firstTokenCompletion"))
        }
        FormRow(model.text("Sort", "排序")) {
            Segments(
                title: model.text("Sort", "排序"),
                choices: [
                    ("default", model.text("By Relevance", "按相关性")),
                    ("alphabetical", model.text("Alphabetical", "按字母")),
                ], selection: model.choice("autocomplete.sortMethod"))
        }
        Divider()
        FormRow(model.text("Accepting", "接受建议")) {
            CheckRow(
                model.text("Add a space at the end", "末尾自动补一个空格"),
                isOn: model.toggle("autocomplete.insertSpaceAutomatically"))
        }
        FormRow(model.text("Immediately Execute", "立即执行")) {
            CheckRow(
                model.text("Show in the list", "在列表中显示"),
                isOn: model.toggle("autocomplete.hideAutoExecuteSuggestion", inverted: true))
            // They mean nothing without the first.
            VStack(alignment: .leading, spacing: 9) {
                CheckRow(
                    model.text("First in the list after a trailing space", "命令以空格结尾时置顶"),
                    isOn: model.toggle("autocomplete.immediatelyExecuteAfterSpace"))
                CheckRow(
                    model.text("Include dangerous commands", "包括危险命令"),
                    model.text("Such as rm and kill; choosing one runs it", "例如 rm、kill，选中后会直接运行"),
                    isOn: model.toggle("autocomplete.immediatelyRunDangerousCommands"))
            }
            .padding(.leading, 22)
            .inactive(model.bool("autocomplete.hideAutoExecuteSuggestion"))
        }
        Divider()
        FormRow(model.text("History", "历史命令")) {
            Segments(
                title: model.text("History", "历史命令"),
                choices: [
                    ("show", model.text("With Completions", "与补全混合")),
                    ("history_only", model.text("History Only", "只显示历史")),
                    ("off", model.text("Off", "关闭")),
                ], selection: model.choice("beta.history.mode"))
            CheckRow(
                model.text("Merge bash, zsh and fish history", "合并 bash、zsh 和 fish 的历史"),
                isOn: model.toggle("beta.history.allShells"))
            CheckRow(
                model.text("Browse history with ↑", "按 ↑ 浏览历史"),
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
