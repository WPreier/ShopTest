//! Etiketten: Code 128 (Zeichensatz B), PDF im Format A6 und ZPL für Etikettendrucker.

/// Muster der Code-128-Zeichen 0 bis 106 (Strich, Lücke, … in Moduleinheiten).
pub const MUSTER: [&str; 107] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212",
    "221213", //
    "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221", "223211",
    "221132", //
    "221231", "213212", "223112", "312131", "311222", "321122", "321221", "312212", "322112",
    "322211", //
    "212123", "212321", "232121", "111323", "131123", "131321", "112313", "132113", "132311",
    "211313", //
    "231113", "231311", "112133", "112331", "132131", "113123", "113321", "133121", "313121",
    "211331", //
    "231131", "213113", "213311", "213131", "311123", "311321", "331121", "312113", "312311",
    "332111", //
    "314111", "221411", "431111", "111224", "111422", "121124", "121421", "141122", "141221",
    "112214", //
    "112412", "122114", "122411", "142112", "142211", "241211", "221114", "413111", "241112",
    "134111", //
    "111242", "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211",
    "212141", //
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311",
    "113141", //
    "114131", "311141", "411131", "211412", "211214", "211232", "2331112",
];

const START_B: usize = 104;
const STOP: usize = 106;

/// Kodiert ASCII-Text 32..126 als Code 128 B. Ergebnis: Breiten in Modulen, beginnend mit einem Strich.
pub fn code128(text: &str) -> Option<Vec<u8>> {
    let mut werte = vec![START_B];
    for c in text.bytes() {
        if !(32..=126).contains(&c) {
            return None;
        }
        werte.push((c - 32) as usize);
    }
    let pruef = werte
        .iter()
        .enumerate()
        .map(|(i, w)| if i == 0 { *w } else { w * i })
        .sum::<usize>()
        % 103;
    werte.push(pruef);
    werte.push(STOP);
    Some(
        werte
            .iter()
            .flat_map(|w| MUSTER[*w].bytes().map(|b| b - b'0'))
            .collect(),
    )
}

/// Liest Code-128-B-Breiten zurück in Text (prüft Start, Prüfzeichen und Stopp).
pub fn code128_lesen(breiten: &[u8]) -> Option<String> {
    if breiten.len() < 6 * 3 + 7 {
        return None;
    }
    let (rumpf, stopp) = breiten.split_at(breiten.len() - 7);
    if stopp.iter().map(|b| (b + b'0') as char).collect::<String>() != MUSTER[STOP]
        || rumpf.len() % 6 != 0
    {
        return None;
    }
    let werte: Vec<usize> = rumpf
        .chunks(6)
        .map(|c| {
            let s: String = c.iter().map(|b| (b + b'0') as char).collect();
            MUSTER.iter().position(|m| *m == s)
        })
        .collect::<Option<Vec<_>>>()?;
    if werte[0] != START_B {
        return None;
    }
    let (daten, pruef) = werte.split_at(werte.len() - 1);
    let soll = daten
        .iter()
        .enumerate()
        .map(|(i, w)| if i == 0 { *w } else { w * i })
        .sum::<usize>()
        % 103;
    if soll != pruef[0] {
        return None;
    }
    Some(daten[1..].iter().map(|w| (*w as u8 + 32) as char).collect())
}

/// Text für PDF-Zeichenketten (WinAnsi, Umlaute als Oktal).
fn pdf_text(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            ' '..='~' => o.push(c),
            _ if (c as u32) <= 0xff => o.push_str(&format!("\\{:03o}", c as u32)),
            _ => o.push('?'),
        }
    }
    o
}

/// Daten auf dem Etikett.
pub struct Inhalt<'a> {
    pub sendungsnummer: &'a str,
    pub absender: Vec<String>,
    pub empfaenger: Vec<String>,
    pub gewicht_g: u32,
    pub produkt: &'a str,
    pub hinweis: &'a str,
}

/// PDF A6 (105 × 148 mm) mit Absender, Empfänger, Strichcode und Klartext.
pub fn pdf(i: &Inhalt) -> Vec<u8> {
    let breite = 297.64;
    let hoehe = 419.53;
    let mut s = String::new();
    let mut y = hoehe - 30.0;
    let zeile = |s: &mut String, groesse: u32, text: &str, y: f64| {
        s.push_str(&format!(
            "BT /F1 {groesse} Tf 20 {y:.1} Td ({}) Tj ET\n",
            pdf_text(text)
        ));
    };
    zeile(
        &mut s,
        9,
        &format!("Absender: {}", i.absender.join(", ")),
        y,
    );
    y -= 30.0;
    zeile(&mut s, 11, "Empfänger:", y);
    for e in &i.empfaenger {
        y -= 18.0;
        zeile(&mut s, 14, e, y);
    }
    y -= 26.0;
    zeile(
        &mut s,
        10,
        &format!(
            "{} · {:.2} kg · {}",
            i.produkt,
            f64::from(i.gewicht_g) / 1000.0,
            i.hinweis
        ),
        y,
    );
    if let Some(b) = code128(i.sendungsnummer) {
        let gesamt: u32 = b.iter().map(|x| u32::from(*x)).sum();
        let modul = (breite - 40.0) / f64::from(gesamt + 20);
        let mut xpos = 20.0 + 10.0 * modul;
        s.push_str("0 g\n");
        for (n, w) in b.iter().enumerate() {
            let bw = f64::from(*w) * modul;
            if n % 2 == 0 {
                s.push_str(&format!("{xpos:.3} 60 {bw:.3} 80 re f\n"));
            }
            xpos += bw;
        }
    }
    zeile(&mut s, 12, i.sendungsnummer, 40.0);
    let objekte = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {breite} {hoehe}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"
        ),
        format!("<< /Length {} >>\nstream\n{s}endstream", s.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    ];
    let mut pdf = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut versatz = Vec::new();
    for (n, o) in objekte.iter().enumerate() {
        versatz.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", n + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objekte.len() + 1).as_bytes(),
    );
    for v in versatz {
        pdf.extend_from_slice(format!("{v:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objekte.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

/// ZPL II für Zebra-kompatible Drucker (203 dpi, 4 × 6 Zoll).
pub fn zpl(i: &Inhalt) -> String {
    let fd = |t: &str| t.replace(['^', '~'], " ");
    let mut z = String::from("^XA^CI28\n");
    z.push_str(&format!(
        "^FO40,30^A0N,22,22^FDAbsender: {}^FS\n",
        fd(&i.absender.join(", "))
    ));
    let mut y = 90;
    for e in &i.empfaenger {
        z.push_str(&format!("^FO40,{y}^A0N,40,40^FD{}^FS\n", fd(e)));
        y += 50;
    }
    z.push_str(&format!(
        "^FO40,{}^A0N,26,26^FD{} {:.2} kg {}^FS\n",
        y + 20,
        fd(i.produkt),
        f64::from(i.gewicht_g) / 1000.0,
        fd(i.hinweis)
    ));
    z.push_str(&format!(
        "^FO40,{}^BY3^BCN,160,Y,N,N^FD{}^FS\n",
        y + 80,
        fd(i.sendungsnummer)
    ));
    z.push_str("^XZ\n");
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muster_sind_gueltig() {
        for (n, m) in MUSTER.iter().enumerate() {
            let s: u32 = m.bytes().map(|b| u32::from(b - b'0')).sum();
            assert_eq!(s, if n == STOP { 13 } else { 11 }, "Muster {n}");
        }
        let mut v = MUSTER.to_vec();
        v.sort_unstable();
        v.dedup();
        assert_eq!(v.len(), 107, "alle Muster verschieden");
    }

    #[test]
    fn strichcode_hin_und_zurueck() {
        let b = code128("PPS00000000017").unwrap();
        assert_eq!(code128_lesen(&b).as_deref(), Some("PPS00000000017"));
        let mut kaputt = b.clone();
        kaputt.swap(10, 11);
        assert_ne!(code128_lesen(&kaputt).as_deref(), Some("PPS00000000017"));
        assert!(code128("Ä").is_none());
    }

    #[test]
    fn pdf_ist_wohlgeformt() {
        let p = pdf(&Inhalt {
            sendungsnummer: "PPS00000000017",
            absender: vec!["PPC".into(), "7441 Pilgersdorf".into()],
            empfaenger: vec![
                "Müller (Büro)".into(),
                "Hauptstraße 1".into(),
                "7000 Eisenstadt".into(),
            ],
            gewicht_g: 1250,
            produkt: "Standard",
            hinweis: "",
        });
        let t = String::from_utf8_lossy(&p);
        assert!(t.starts_with("%PDF-1.4") && t.trim_end().ends_with("%%EOF"));
        assert!(t.contains("M\\374ller \\(B\\374ro\\)"));
        // xref-Versatz stimmt
        let start: usize = t
            .rsplit("startxref\n")
            .next()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(p[start..].starts_with(b"xref"));
        // Jeder Objektversatz zeigt auf "n 0 obj".
        let xref = String::from_utf8_lossy(&p[start..]).into_owned();
        for (n, zeile) in xref.lines().skip(3).take(5).enumerate() {
            let v: usize = zeile[..10].parse().unwrap();
            assert!(
                p[v..].starts_with(format!("{} 0 obj", n + 1).as_bytes()),
                "Objekt {}",
                n + 1
            );
        }
    }
}
