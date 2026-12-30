#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::Command;
use windows::core::HSTRING;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_SETFOREGROUND, MB_YESNO,
};

static PAYLOAD: &[u8] = include_bytes!("../../target/release/lumo.exe");

struct Strings {
    title: &'static str,
    prompt: &'static str,
    extract_err: &'static str,
    exit_err: &'static str,
    run_err: &'static str,
}

fn strings() -> Strings {
    // Primary Windows LANGID (low 10 bits of GetUserDefaultUILanguage).
    let primary = unsafe { GetUserDefaultUILanguage() } & 0x03FF;
    match primary {
        // Spanish
        0x0A => Strings {
            title: "Instalación de Lumo",
            prompt: "¿Instalar Lumo para el usuario actual?\n\nSe instalará en:\n%LOCALAPPDATA%\\Programs\\Lumo\\lumo.exe\n\nIncluye un acceso directo en el menú Inicio y una entrada en Aplicaciones instaladas. Tu barra de tareas de Windows siempre regresa cuando cierras Lumo.",
            extract_err: "No se pudo extraer el paquete de instalación de Lumo:",
            exit_err: "La instalación de Lumo finalizó con estado:",
            run_err: "No se pudo ejecutar el instalador de Lumo:",
        },
        // French
        0x0C => Strings {
            title: "Installation de Lumo",
            prompt: "Installer Lumo pour l'utilisateur actuel ?\n\nIl sera installé dans :\n%LOCALAPPDATA%\\Programs\\Lumo\\lumo.exe\n\nInclut un raccourci dans le menu Démarrer et une entrée dans Applications installées. Votre barre des tâches Windows revient toujours lorsque Lumo se ferme.",
            extract_err: "Impossible d'extraire le programme d'installation de Lumo :",
            exit_err: "L'installation de Lumo s'est terminée avec le statut :",
            run_err: "Impossible de lancer le programme d'installation de Lumo :",
        },
        // German
        0x07 => Strings {
            title: "Lumo Setup",
            prompt: "Lumo für den aktuellen Benutzer installieren?\n\nInstallationspfad:\n%LOCALAPPDATA%\\Programs\\Lumo\\lumo.exe\n\nEnthält eine Startmenü-Verknüpfung und einen Eintrag in den installierten Apps. Die Windows-Taskleiste kehrt immer zurück, wenn Lumo beendet wird.",
            extract_err: "Lumo-Installationspaket konnte nicht entpackt werden:",
            exit_err: "Lumo-Installation wurde beendet mit Status:",
            run_err: "Lumo-Installationsprogramm konnte nicht gestartet werden:",
        },
        // Portuguese
        0x16 => Strings {
            title: "Instalação do Lumo",
            prompt: "Instalar o Lumo para o usuário atual?\n\nSerá instalado em:\n%LOCALAPPDATA%\\Programs\\Lumo\\lumo.exe\n\nInclui um atalho no menu Iniciar e uma entrada em Aplicativos instalados. Sua barra de tarefas do Windows sempre retorna quando o Lumo é fechado.",
            extract_err: "Falha ao extrair o pacote de instalação do Lumo:",
            exit_err: "A instalação do Lumo terminou com status:",
            run_err: "Falha ao executar o instalador do Lumo:",
        },
        // Default: English
        _ => Strings {
            title: "Lumo Setup",
            prompt: "Install Lumo for the current user?\n\nIt will be installed to:\n%LOCALAPPDATA%\\Programs\\Lumo\\lumo.exe\n\nIncludes a Start Menu shortcut and an entry in Installed apps. Your Windows taskbar always returns when Lumo closes.",
            extract_err: "Failed to extract Lumo installer payload:",
            exit_err: "Lumo installation exited with status:",
            run_err: "Failed to run Lumo installer:",
        },
    }
}

fn show_error(title: &str, msg: &str) {
    let text = HSTRING::from(msg);
    let cap = HSTRING::from(title);
    unsafe {
        MessageBoxW(None, &text, &cap, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
}

fn confirm_install(s: &Strings) -> bool {
    let prompt = HSTRING::from(s.prompt);
    let cap = HSTRING::from(s.title);
    unsafe {
        MessageBoxW(None, &prompt, &cap, MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND) == IDYES
    }
}

fn main() {
    let s = strings();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let silent = args.iter().any(|a| {
        let low = a.to_ascii_lowercase();
        low == "--silent" || low == "/s" || low == "-s"
    });

    if !silent && !confirm_install(&s) {
        return;
    }

    let payload_path = std::env::temp_dir().join(format!("lumo-setup-payload-{}.exe", std::process::id()));
    if let Err(e) = std::fs::write(&payload_path, PAYLOAD) {
        if !silent {
            show_error(s.title, &format!("{}\n{e}", s.extract_err));
        }
        std::process::exit(1);
    }

    let status = Command::new(&payload_path).arg("--install").status();
    let _ = std::fs::remove_file(&payload_path);

    match status {
        Ok(st) if st.success() => {}
        Ok(st) => {
            if !silent {
                show_error(s.title, &format!("{} {st}", s.exit_err));
            }
            std::process::exit(1);
        }
        Err(e) => {
            if !silent {
                show_error(s.title, &format!("{}\n{e}", s.run_err));
            }
            std::process::exit(1);
        }
    }
}
