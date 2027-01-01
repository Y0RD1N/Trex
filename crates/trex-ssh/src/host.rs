//! Un equipo al que se entra por SSH, como lo escribe la persona.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Host {
    /// `usuario@equipo`, una dirección o un nombre de `~/.ssh/config`.
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl Host {
    /// Lo que se escribe para entrar: `pi@raspberrypi.local`, `pi@192.168.1.20:2222` o la orden entera, `ssh -p 2222 pi@raspberrypi`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (mut target, mut port, mut words) = (None, None, text.split_whitespace());
        let number = |text: &str| text.parse::<u16>().ok().filter(|port| *port > 0).ok_or_else(|| format!("«{text}» no es un puerto."));
        while let Some(word) = words.next() {
            match word {
                "ssh" if target.is_none() => {}
                "-p" => port = Some(number(words.next().ok_or("Falta el puerto detrás de -p.")?)?),
                _ if word.starts_with('-') => return Err(format!("La opción {word} no se puede usar aquí. Ponla en tu archivo ~/.ssh/config y escribe el nombre del equipo.")),
                _ if target.is_some() => return Err("Escribe solo el equipo, por ejemplo pi@raspberrypi.local.".into()),
                _ => target = Some(word.to_string()),
            }
        }
        let mut target = target.ok_or("Escribe el equipo, por ejemplo pi@raspberrypi.local.")?;
        // Una dirección IPv6 lleva varios «:»; con puerto va entre corchetes.
        if let Some((name, end)) = target.rsplit_once(':').filter(|(name, _)| !name.contains(':') || name.ends_with(']')) { port = Some(number(end)?); target = name.into(); }
        let target = target.replace(['[', ']'], "");
        let (user, name) = target.rsplit_once('@').map_or((None, target.as_str()), |(user, name)| (Some(user), name));
        let plain = |text: &str| !text.is_empty() && !text.starts_with('-') && text.chars().all(|letter| letter.is_alphanumeric() || "._-:%+\\".contains(letter));
        if !plain(name) || !user.is_none_or(plain) { return Err(format!("«{target}» no es un equipo. Escríbelo como pi@raspberrypi.local.")); }
        Ok(Self { target, port })
    }

    /// Cómo se le llama si la persona no dice otra cosa: el equipo, sin el usuario ni el dominio. Una dirección se queda entera.
    pub fn name(&self) -> &str {
        let name = self.target.rsplit_once('@').map_or(self.target.as_str(), |(_, name)| name);
        if name.parse::<std::net::IpAddr>().is_ok() { name } else { name.split('.').next().unwrap_or(name) }
    }
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.target)?; self.port.map_or(Ok(()), |port| write!(f, ":{port}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_computer_is_written_in_any_of_the_usual_ways() {
        for (text, target, port, name) in [
            ("pi@raspberrypi.local", "pi@raspberrypi.local", None, "raspberrypi"), ("  raspberry ", "raspberry", None, "raspberry"), ("pi@192.168.1.20:2222", "pi@192.168.1.20", Some(2222), "192.168.1.20"),
            ("ssh -p 2222 pi@raspberrypi", "pi@raspberrypi", Some(2222), "raspberrypi"), ("ssh pi@raspberrypi -p 22", "pi@raspberrypi", Some(22), "raspberrypi"),
            ("pi@fd00::5", "pi@fd00::5", None, "fd00::5"), ("pi@[fd00::5]:2200", "pi@fd00::5", Some(2200), "fd00::5"),
        ] { let host = Host::parse(text).unwrap(); assert_eq!((host.target.as_str(), host.port, host.name()), (target, port, name), "{text}"); }
    }

    #[test]
    fn nothing_written_can_become_an_option_or_an_order() {
        for text in ["", "ssh", "-oProxyCommand=calc", "pi@-oProxyCommand=calc", "pi@casa;reboot", "pi@$(reboot)", "a b", "pi@casa:puerto", "pi@casa:0", "-p 22", "pi@casa -L 80:a:80", "@casa", "pi@"] { assert!(Host::parse(text).is_err(), "{text}"); }
    }
}
