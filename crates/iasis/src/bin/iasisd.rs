use anyhow::Result;
use clap::Parser;
use iasis::{
    agent::{Agent, Options},
    parse_serial,
};

#[derive(Parser)]
#[command(
    name = "iasisd",
    version,
    about = "Manage connected Iasis hubs, store restore images and run device restores."
)]
struct Arguments {
    /// Limit the agent to one hub
    #[arg(long, value_parser = parse_serial)]
    serial: Option<u64>,
}

fn main() -> Result<()> {
    // The usbmuxd the agent serves would otherwise move every device it sees
    // back to its initial USB mode, including devices it isn't restoring and
    // iPads that internet sharing moved to their network mode.
    #[cfg(any(target_os = "linux", windows))]
    // SAFETY: no other thread runs yet.
    unsafe {
        std::env::set_var("USBMUXD_DEFAULT_DEVICE_MODE", "0")
    };
    iasis::native::run_if_worker();
    iasis::logging::system();
    let arguments = Arguments::parse();
    let options = Options {
        serial: arguments.serial,
    };
    // The server sets the process environment, so it starts before any other thread.
    #[cfg(target_os = "linux")]
    let _mux = iasis::native::mux::serve()?;
    #[cfg(windows)]
    let Some(options) = service::run(options)? else {
        return Ok(());
    };
    let agent = Agent::new()?;
    // Release the lease so another host can claim the hub immediately.
    let releasing = agent.clone();
    ctrlc::set_handler(move || {
        releasing.release();
        std::process::exit(0);
    })?;
    agent.run(&options)
}

#[cfg(windows)]
mod service {
    use std::{
        ffi::OsString,
        sync::{Mutex, mpsc},
        thread,
        time::Duration,
    };

    use anyhow::Result;
    use iasis::agent::{Agent, Options};
    use windows_service::{
        define_windows_service,
        service::{
            ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
            ServiceType,
        },
        service_control_handler::{self, ServiceControlHandlerResult},
        service_dispatcher,
    };

    const NAME: &str = "iasisd";

    static OPTIONS: Mutex<Option<Options>> = Mutex::new(None);

    define_windows_service!(entry, serve);

    /// Return the options for console startup when SCM did not launch this process.
    pub fn run(options: Options) -> Result<Option<Options>> {
        *OPTIONS.lock().unwrap() = Some(options);
        match service_dispatcher::start(NAME, entry) {
            Ok(()) => Ok(None),
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error()
                    == Some(
                        windows_sys::Win32::Foundation::ERROR_FAILED_SERVICE_CONTROLLER_CONNECT
                            as i32,
                    ) =>
            {
                Ok(OPTIONS.lock().unwrap().take())
            }
            Err(error) => Err(error.into()),
        }
    }

    fn serve(_: Vec<OsString>) {
        let (ended, end) = mpsc::channel::<Option<anyhow::Error>>();
        let stopping = ended.clone();
        let status = match service_control_handler::register(NAME, move |control| match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = stopping.send(None);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }) {
            Ok(status) => status,
            Err(error) => {
                log::error!("{error}");
                return;
            }
        };
        let report = |state, exit_code| {
            let _ = status.set_service_status(ServiceStatus {
                service_type: ServiceType::OWN_PROCESS,
                current_state: state,
                controls_accepted: if state == ServiceState::Running {
                    ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
                } else {
                    ServiceControlAccept::empty()
                },
                exit_code,
                checkpoint: 0,
                wait_hint: Duration::from_secs(10),
                process_id: None,
            });
        };
        let Some(options) = OPTIONS.lock().unwrap().take() else {
            return;
        };
        let agent = match Agent::new() {
            Ok(agent) => agent,
            Err(error) => fail(&error),
        };
        report(ServiceState::Running, ServiceExitCode::Win32(0));
        {
            let agent = agent.clone();
            thread::spawn(move || {
                let _ = ended.send(agent.run(&options).err());
            });
        }
        let failure = end.recv().ok().flatten();
        if let Some(error) = failure {
            agent.release();
            fail(&error);
        }
        report(ServiceState::StopPending, ServiceExitCode::Win32(0));
        agent.release();
        report(ServiceState::Stopped, ServiceExitCode::Win32(0));
    }

    /// SCM restarts a failed service only if the process exits without reporting a normal
    /// stop.
    fn fail(error: &anyhow::Error) -> ! {
        log::error!("{error:#}");
        std::process::exit(1)
    }
}
