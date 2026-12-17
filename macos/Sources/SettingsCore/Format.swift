import Foundation

public enum Format {
    /// Decimal megabytes, as Finder counts them.
    public static func megabytes(_ bytes: UInt64) -> String {
        String(format: "%.1f MB", Double(bytes) / 1_000_000)
    }

    public static func checkTime(_ seconds: Int64, zh: Bool, timeZone: TimeZone = .current) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let time = calendar.dateComponents(
            [.year, .month, .day, .hour, .minute], from: Date(timeIntervalSince1970: TimeInterval(seconds)))
        return String(
            format: zh ? "%04d年%02d月%02d日 %02d:%02d" : "%04d-%02d-%02d %02d:%02d",
            time.year ?? 0, time.month ?? 0, time.day ?? 0, time.hour ?? 0, time.minute ?? 0)
    }
}
