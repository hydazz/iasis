import OSLog

nonisolated enum Log {
    private static let subsystem = "tools.iasis"

    static let agent = Logger(
        subsystem: subsystem,
        category: "agent"
    )
}
