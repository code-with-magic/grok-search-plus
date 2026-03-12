#[derive(Debug, Clone)]
pub enum Command {
    Stdio,
    Http(HttpArgs),
    Help,
}

#[derive(Debug, Clone)]
pub struct HttpArgs {
    pub bind: String,
}

pub fn parse_args<I>(mut args: I) -> Command
where
    I: Iterator<Item = String>,
{
    let _bin = args.next();
    match args.next().as_deref() {
        Some("--help") | Some("-h") | Some("help") => Command::Help,
        Some("http") => {
            let mut bind = "127.0.0.1:8000".to_string();
            while let Some(arg) = args.next() {
                if arg == "--bind" {
                    if let Some(value) = args.next() {
                        bind = value;
                    }
                }
            }
            Command::Http(HttpArgs { bind })
        }
        _ => Command::Stdio,
    }
}
