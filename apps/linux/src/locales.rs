//! The languages and regions Setup Assistant accepts.

use std::sync::OnceLock;

pub struct Language {
    pub id: &'static str,
    pub name: &'static str,
}

pub struct Region {
    pub id: &'static str,
    pub name: &'static str,
    pub locale: &'static str,
}

/// Setup Assistant accepts these language tags.
const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("bg", "Bulgarian"),
    ("bn", "Bangla"),
    ("ca", "Catalan"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("en", "English"),
    ("en-AU", "English (Australia)"),
    ("en-CA", "English (Canada)"),
    ("en-GB", "English (United Kingdom)"),
    ("en-IN", "English (India)"),
    ("en-PH", "English (Philippines)"),
    ("en-US", "English (United States)"),
    ("es", "Spanish"),
    ("es-419", "Spanish (Latin America)"),
    ("es-US", "Spanish (United States)"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fr-CA", "French (Canada)"),
    ("gu", "Gujarati"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hr", "Croatian"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("kk", "Kazakh"),
    ("kk-Cyrl", "Kazakh (Cyrillic)"),
    ("kn", "Kannada"),
    ("ko", "Korean"),
    ("lt", "Lithuanian"),
    ("ml", "Malayalam"),
    ("mr", "Marathi"),
    ("ms", "Malay"),
    ("nb", "Norwegian Bokmål"),
    ("nl", "Dutch"),
    ("or", "Odia"),
    ("pa", "Punjabi"),
    ("pl", "Polish"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("pt-PT", "Portuguese (Portugal)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("vi", "Vietnamese"),
    ("zh-HK", "Chinese (Hong Kong)"),
    ("zh-Hans", "Chinese, Simplified"),
    ("zh-Hant", "Chinese, Traditional"),
    ("zh-Hant-HK", "Chinese, Traditional (Hong Kong)"),
];

/// Setup Assistant accepts these regional formats.
const REGIONS: &[(&str, &str)] = &[
    ("en_001", "World"),
    ("es_003", "North America"),
    ("en_150", "Europe"),
    ("es_419", "Latin America"),
    ("ca_AD", "Andorra"),
    ("ar_AE", "United Arab Emirates"),
    ("en_AG", "Antigua & Barbuda"),
    ("en_AI", "Anguilla"),
    ("en_AL", "Albania"),
    ("pt_AO", "Angola"),
    ("es_AR", "Argentina"),
    ("en_AS", "American Samoa"),
    ("de_AT", "Austria"),
    ("en_AU", "Australia"),
    ("nl_AW", "Aruba"),
    ("sv_AX", "Åland Islands"),
    ("hr_BA", "Bosnia & Herzegovina"),
    ("en_BB", "Barbados"),
    ("bn_BD", "Bangladesh"),
    ("nl_BE", "Belgium"),
    ("fr_BF", "Burkina Faso"),
    ("bg_BG", "Bulgaria"),
    ("ar_BH", "Bahrain"),
    ("en_BI", "Burundi"),
    ("fr_BJ", "Benin"),
    ("fr_BL", "St. Barthélemy"),
    ("en_BM", "Bermuda"),
    ("ms_BN", "Brunei"),
    ("es_BO", "Bolivia"),
    ("es_BQ", "Caribbean Netherlands"),
    ("pt_BR", "Brazil"),
    ("en_BS", "Bahamas"),
    ("en_BW", "Botswana"),
    ("ru_BY", "Belarus"),
    ("en_BZ", "Belize"),
    ("en_CA", "Canada"),
    ("en_CC", "Cocos (Keeling) Islands"),
    ("fr_CD", "Congo - Kinshasa"),
    ("fr_CF", "Central African Republic"),
    ("fr_CG", "Congo - Brazzaville"),
    ("de_CH", "Switzerland"),
    ("fr_CI", "Côte d'Ivoire"),
    ("en_CK", "Cook Islands"),
    ("es_CL", "Chile"),
    ("fr_CM", "Cameroon"),
    ("zh_CN", "China mainland"),
    ("es_CO", "Colombia"),
    ("es_CR", "Costa Rica"),
    ("es_CU", "Cuba"),
    ("pt_CV", "Cape Verde"),
    ("es_CW", "Curaçao"),
    ("en_CX", "Christmas Island"),
    ("el_CY", "Cyprus"),
    ("cs_CZ", "Czechia"),
    ("de_DE", "Germany"),
    ("en_DG", "Diego Garcia"),
    ("fr_DJ", "Djibouti"),
    ("da_DK", "Denmark"),
    ("en_DM", "Dominica"),
    ("es_DO", "Dominican Republic"),
    ("ar_DZ", "Algeria"),
    ("es_EA", "Ceuta & Melilla"),
    ("es_EC", "Ecuador"),
    ("en_EE", "Estonia"),
    ("ar_EG", "Egypt"),
    ("ar_EH", "Western Sahara"),
    ("ar_ER", "Eritrea"),
    ("es_ES", "Spain"),
    ("fi_FI", "Finland"),
    ("en_FJ", "Fiji"),
    ("en_FK", "Falkland Islands"),
    ("en_FM", "Micronesia"),
    ("fr_FR", "France"),
    ("fr_GA", "Gabon"),
    ("en_GB", "United Kingdom"),
    ("en_GD", "Grenada"),
    ("en_GE", "Georgia"),
    ("fr_GF", "French Guiana"),
    ("en_GG", "Guernsey"),
    ("en_GH", "Ghana"),
    ("en_GI", "Gibraltar"),
    ("da_GL", "Greenland"),
    ("en_GM", "Gambia"),
    ("fr_GN", "Guinea"),
    ("fr_GP", "Guadeloupe"),
    ("es_GQ", "Equatorial Guinea"),
    ("el_GR", "Greece"),
    ("en_GS", "South Georgia & South Sandwich Islands"),
    ("es_GT", "Guatemala"),
    ("en_GU", "Guam"),
    ("pt_GW", "Guinea-Bissau"),
    ("en_GY", "Guyana"),
    ("zh_HK", "Hong Kong"),
    ("es_HN", "Honduras"),
    ("hr_HR", "Croatia"),
    ("es_HT", "Haiti"),
    ("hu_HU", "Hungary"),
    ("es_IC", "Canary Islands"),
    ("id_ID", "Indonesia"),
    ("en_IE", "Ireland"),
    ("he_IL", "Israel"),
    ("en_IM", "Isle of Man"),
    ("hi_IN", "India"),
    ("en_IO", "British Indian Ocean Territory"),
    ("ar_IQ", "Iraq"),
    ("it_IT", "Italy"),
    ("en_JE", "Jersey"),
    ("en_JM", "Jamaica"),
    ("ar_JO", "Jordan"),
    ("ja_JP", "Japan"),
    ("en_KE", "Kenya"),
    ("ru_KG", "Kyrgyzstan"),
    ("en_KI", "Kiribati"),
    ("ar_KM", "Comoros"),
    ("en_KN", "St. Kitts & Nevis"),
    ("ko_KP", "North Korea"),
    ("ko_KR", "South Korea"),
    ("ar_KW", "Kuwait"),
    ("en_KY", "Cayman Islands"),
    ("ru_KZ", "Kazakhstan"),
    ("ar_LB", "Lebanon"),
    ("en_LC", "St. Lucia"),
    ("de_LI", "Liechtenstein"),
    ("ta_LK", "Sri Lanka"),
    ("en_LR", "Liberia"),
    ("en_LS", "Lesotho"),
    ("lt_LT", "Lithuania"),
    ("fr_LU", "Luxembourg"),
    ("en_LV", "Latvia"),
    ("ar_LY", "Libya"),
    ("ar_MA", "Morocco"),
    ("fr_MC", "Monaco"),
    ("ro_MD", "Moldova"),
    ("fr_MF", "St. Martin"),
    ("en_MG", "Madagascar"),
    ("en_MH", "Marshall Islands"),
    ("fr_ML", "Mali"),
    ("en_MM", "Myanmar (Burma)"),
    ("zh_MO", "Macao"),
    ("en_MP", "Northern Mariana Islands"),
    ("fr_MQ", "Martinique"),
    ("ar_MR", "Mauritania"),
    ("en_MS", "Montserrat"),
    ("en_MT", "Malta"),
    ("fr_MU", "Mauritius"),
    ("en_MV", "Maldives"),
    ("en_MW", "Malawi"),
    ("es_MX", "Mexico"),
    ("ms_MY", "Malaysia"),
    ("pt_MZ", "Mozambique"),
    ("en_NA", "Namibia"),
    ("fr_NC", "New Caledonia"),
    ("fr_NE", "Niger"),
    ("en_NF", "Norfolk Island"),
    ("en_NG", "Nigeria"),
    ("es_NI", "Nicaragua"),
    ("nl_NL", "Netherlands"),
    ("nb_NO", "Norway"),
    ("en_NR", "Nauru"),
    ("en_NU", "Niue"),
    ("en_NZ", "New Zealand"),
    ("ar_OM", "Oman"),
    ("es_PA", "Panama"),
    ("es_PE", "Peru"),
    ("fr_PF", "French Polynesia"),
    ("en_PG", "Papua New Guinea"),
    ("en_PH", "Philippines"),
    ("en_PK", "Pakistan"),
    ("pl_PL", "Poland"),
    ("fr_PM", "St. Pierre & Miquelon"),
    ("en_PN", "Pitcairn Islands"),
    ("es_PR", "Puerto Rico"),
    ("ar_PS", "Palestinian Territories"),
    ("pt_PT", "Portugal"),
    ("en_PW", "Palau"),
    ("es_PY", "Paraguay"),
    ("ar_QA", "Qatar"),
    ("fr_RE", "Réunion"),
    ("ro_RO", "Romania"),
    ("ru_RU", "Russia"),
    ("en_RW", "Rwanda"),
    ("ar_SA", "Saudi Arabia"),
    ("en_SB", "Solomon Islands"),
    ("fr_SC", "Seychelles"),
    ("ar_SD", "Sudan"),
    ("sv_SE", "Sweden"),
    ("en_SG", "Singapore"),
    ("en_SH", "St. Helena"),
    ("sl_SI", "Slovenia"),
    ("nb_SJ", "Svalbard & Jan Mayen"),
    ("sk_SK", "Slovakia"),
    ("en_SL", "Sierra Leone"),
    ("it_SM", "San Marino"),
    ("fr_SN", "Senegal"),
    ("ar_SO", "Somalia"),
    ("nl_SR", "Suriname"),
    ("ar_SS", "South Sudan"),
    ("pt_ST", "São Tomé & Príncipe"),
    ("es_SV", "El Salvador"),
    ("en_SX", "Sint Maarten"),
    ("ar_SY", "Syria"),
    ("en_SZ", "Eswatini"),
    ("en_TC", "Turks & Caicos Islands"),
    ("ar_TD", "Chad"),
    ("fr_TG", "Togo"),
    ("th_TH", "Thailand"),
    ("en_TK", "Tokelau"),
    ("pt_TL", "Timor-Leste"),
    ("ar_TN", "Tunisia"),
    ("en_TO", "Tonga"),
    ("tr_TR", "Türkiye"),
    ("en_TT", "Trinidad & Tobago"),
    ("en_TV", "Tuvalu"),
    ("zh_TW", "Taiwan"),
    ("en_TZ", "Tanzania"),
    ("uk_UA", "Ukraine"),
    ("en_UG", "Uganda"),
    ("en_UM", "U.S. Outlying Islands"),
    ("en_US", "United States"),
    ("es_UY", "Uruguay"),
    ("it_VA", "Vatican City"),
    ("en_VC", "St. Vincent & Grenadines"),
    ("es_VE", "Venezuela"),
    ("en_VG", "British Virgin Islands"),
    ("en_VI", "U.S. Virgin Islands"),
    ("vi_VN", "Vietnam"),
    ("en_VU", "Vanuatu"),
    ("fr_WF", "Wallis & Futuna"),
    ("en_WS", "Samoa"),
    ("ar_YE", "Yemen"),
    ("fr_YT", "Mayotte"),
    ("en_ZA", "South Africa"),
    ("en_ZM", "Zambia"),
    ("en_ZW", "Zimbabwe"),
];

fn sort_key(name: &str) -> String {
    name.replace('Å', "A").to_lowercase()
}

/// Sorted by name.
pub fn languages() -> &'static [Language] {
    static SORTED: OnceLock<Vec<Language>> = OnceLock::new();
    SORTED.get_or_init(|| {
        let mut languages: Vec<Language> = LANGUAGES
            .iter()
            .map(|&(id, name)| Language { id, name })
            .collect();
        languages.sort_by_key(|language| sort_key(language.name));
        languages
    })
}

/// Sorted by name.
pub fn regions() -> &'static [Region] {
    static SORTED: OnceLock<Vec<Region>> = OnceLock::new();
    SORTED.get_or_init(|| {
        let mut regions: Vec<Region> = REGIONS
            .iter()
            .map(|&(locale, name)| Region {
                id: region_of(locale),
                name,
                locale,
            })
            .collect();
        regions.sort_by_key(|region| sort_key(region.name));
        regions
    })
}

pub fn region_name(id: &str) -> Option<&'static str> {
    REGIONS
        .iter()
        .find(|(locale, _)| region_of(locale) == id)
        .map(|(_, name)| *name)
}

/// The region of a locale identifier: `AU` in `en_AU`. A locale without one is its own region.
pub fn region_of(locale: &str) -> &str {
    let base = locale.split('@').next().unwrap_or(locale);
    match base.rsplit_once('_') {
        Some((_, region))
            if region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit())
                || region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase()) =>
        {
            region
        }
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locale_names_its_region() {
        for (locale, region) in [
            ("en_AU", "AU"),
            ("en_001", "001"),
            ("zh_Hant_TW", "TW"),
            ("en", "en"),
        ] {
            assert_eq!(region_of(locale), region, "{locale}");
        }
    }

    #[test]
    fn every_region_has_its_own_id_and_resolves_to_its_name() {
        let mut ids: Vec<&str> = regions().iter().map(|region| region.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), REGIONS.len());
        for region in regions() {
            assert_eq!(region_name(region.id), Some(region.name));
        }
    }
}
