import OSLog

nonisolated enum Log {
    private static let subsystem = "tools.iasis"

    static let application = Logger(subsystem: subsystem, category: "application")

    static let agent = Logger(
        subsystem: subsystem,
        category: "agent"
    )
}
