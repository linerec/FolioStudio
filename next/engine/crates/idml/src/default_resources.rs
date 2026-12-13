//! IDML resources present in a newly created document.
pub struct Element {
    pub tag: &'static str,
    pub id: Option<&'static str>,
    pub xml: &'static str,
}

pub struct Resources {
    pub part: &'static str,
    pub elements: &'static [Element],
    pub before: &'static [&'static str],
}

impl Resources {
    pub fn write_to(&self, xml: &mut String) {
        for element in self.elements {
            xml.push('\t');
            xml.push_str(element.xml);
            xml.push('\n');
        }
    }
}

macro_rules! stroke {
    ($name:literal) => {
        Element {
            tag: "StrokeStyle",
            id: Some(concat!("StrokeStyle/$ID/", $name)),
            xml: concat!(
                "<StrokeStyle Self=\"StrokeStyle/$ID/",
                $name,
                "\" Name=\"$ID/",
                $name,
                "\" />"
            ),
        }
    };
}

pub const STROKES: Resources = Resources {
    part: "Resources/Graphic.xml",
    before: &[
        "DashedStrokeStyle",
        "DottedStrokeStyle",
        "StripedStrokeStyle",
    ],
    elements: &[
        stroke!("Triple_Stroke"),
        stroke!("ThickThinThick"),
        stroke!("ThinThickThin"),
        stroke!("ThickThick"),
        stroke!("ThickThin"),
        stroke!("ThinThick"),
        stroke!("ThinThin"),
        stroke!("Japanese Dots"),
        stroke!("White Diamond"),
        stroke!("Left Slant Hash"),
        stroke!("Right Slant Hash"),
        stroke!("Straight Hash"),
        stroke!("Wavy"),
        stroke!("Canned Dotted"),
        stroke!("Canned Dashed 3x2"),
        stroke!("Canned Dashed 4x4"),
        stroke!("Dashed"),
        stroke!("Solid"),
    ],
};

pub const CONDITIONS: Resources = Resources {
    part: "designmap.xml",
    before: &["TextVariable", "Tags", "Layer", "MasterSpread", "Spread"],
    elements: &[Element {
        tag: "ConditionalTextPreference",
        id: None,
        xml: r#"<ConditionalTextPreference ShowConditionIndicators="ShowIndicators" ActiveConditionSet="n" />"#,
    }],
};

pub const TOC_ID: &str = "TOCStyle/$ID/DefaultTOCStyleName";

pub const TOC: Resources = Resources {
    part: "Resources/Styles.xml",
    before: &[
        "RootCellStyleGroup",
        "RootTableStyleGroup",
        "RootObjectStyleGroup",
        "TrapPreset",
    ],
    elements: &[Element {
        tag: "TOCStyle",
        id: Some(TOC_ID),
        xml: r#"<TOCStyle Self="TOCStyle/$ID/DefaultTOCStyleName" TitleStyle="ParagraphStyle/$ID/[No paragraph style]" Title="Contents" Name="$ID/DefaultTOCStyleName" RunIn="false" IncludeHidden="false" IncludeBookDocuments="false" CreateBookmarks="true" SetStoryDirection="Horizontal" NumberedParagraphs="IncludeFullParagraph" RemoveForcedLineBreak="false" MakeAnchor="false" />"#,
    }],
};

macro_rules! trap {
    ($id:expr, $name:literal) => {
        Element {
            tag: "TrapPreset",
            id: Some($id),
            xml: concat!(r#"<TrapPreset Self="TrapPreset/"#, $name, r#"" Name=""#, $name,
                r#"" DefaultTrapWidth="0.25" BlackWidth="0.5" TrapJoin="MiterEndJoin" TrapEnd="MiterTrapEnds" ObjectsToImages="true" ImagesToImages="true" InternalImages="false" OneBitImages="true" ImagePlacement="CenterEdges" StepThreshold="10" BlackColorThreshold="100" BlackDensity="1.6" SlidingTrapThreshold="70" ColorReduction="100" />"#),
        }
    };
}

pub const TRAPS: Resources = Resources {
    part: "Resources/Styles.xml",
    before: &[],
    elements: &[
        trap!(folio_model::traps::NO_TRAP_PRESET, "$ID/k[No Trap Preset]"),
        trap!(
            folio_model::traps::DEFAULT_PRESET,
            "$ID/kDefaultTrapStyleName"
        ),
    ],
};
