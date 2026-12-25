//! Color labels are stored as the name that the user sees.

/// Names in the languages of Lightroom, and those of its other two sets of labels.
const NAMES: [(&str, &[&str]); 5] = [
    (
        "Red",
        &[
            "red",
            "rot",
            "rouge",
            "rojo",
            "rosso",
            "rood",
            "vermelho",
            "röd",
            "レッド",
            "红色",
            "紅色",
            "빨강",
            "select",
            "to delete",
        ],
    ),
    (
        "Yellow",
        &[
            "yellow",
            "gelb",
            "jaune",
            "amarillo",
            "giallo",
            "geel",
            "amarelo",
            "gul",
            "イエロー",
            "黄色",
            "黃色",
            "노랑",
            "second",
            "color correction needed",
        ],
    ),
    (
        "Green",
        &[
            "green",
            "grün",
            "vert",
            "verde",
            "groen",
            "grön",
            "グリーン",
            "绿色",
            "綠色",
            "녹색",
            "approved",
            "good to use",
        ],
    ),
    (
        "Blue",
        &[
            "blue",
            "blau",
            "bleu",
            "azul",
            "blu",
            "blauw",
            "blå",
            "ブルー",
            "蓝色",
            "藍色",
            "파랑",
            "review",
            "retouching needed",
        ],
    ),
    (
        "Purple",
        &[
            "purple",
            "lila",
            "violett",
            "violet",
            "pourpre",
            "púrpura",
            "morado",
            "viola",
            "paars",
            "roxo",
            "パープル",
            "紫色",
            "자주",
            "to do",
            "to print",
        ],
    ),
];

pub fn color(label: &str) -> Option<&'static str> {
    let label = label.trim().to_lowercase();
    let mut known = NAMES.iter();
    let found = known.find(|(_, names)| names.contains(&label.as_str()));
    found.map(|(color, _)| *color)
}
