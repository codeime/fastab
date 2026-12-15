use core_foundation::{
    array::{
        CFArray, CFArrayAppendValue, CFArrayCreateMutable, CFMutableArrayRef, kCFTypeArrayCallBacks,
    },
    base::{CFRelease, CFType, TCFType, kCFAllocatorDefault},
    dictionary::{
        CFDictionary, CFDictionaryCreate, kCFTypeDictionaryKeyCallBacks,
        kCFTypeDictionaryValueCallBacks,
    },
    number::CFNumber,
    string::CFString,
};
use core_foundation_sys::locale::CFLocaleCopyPreferredLanguages;
use core_text::font_descriptor::{
    TraitAccessors, kCTFontFamilyNameAttribute, kCTFontItalicTrait, kCTFontSlantTrait,
    kCTFontTraitsAttribute, kCTFontWeightTrait,
};
use core_text::{
    font::{CTFont, cascade_list_for_languages},
    font_descriptor::{
        CTFontDescriptor, CTFontDescriptorCreateWithAttributes, kCTFontCascadeListAttribute,
        kCTFontFeatureSettingsAttribute,
    },
};
use font_kit::font::Font as FontKitFont;
use gpui::{FontFallbacks, FontFeatures};
use objc2_core_text::{kCTFontOpenTypeFeatureTag, kCTFontOpenTypeFeatureValue};

pub fn apply_features_and_fallbacks(
    font: &mut FontKitFont,
    features: &FontFeatures,
    fallbacks: Option<&FontFallbacks>,
) -> anyhow::Result<()> {
    unsafe {
        let native_font = font.native_font();
        let attrs = font_attributes(features, fallbacks, Some(&native_font));
        let new_descriptor = CTFontDescriptorCreateWithAttributes(attrs.as_concrete_TypeRef());
        let new_descriptor = CTFontDescriptor::wrap_under_create_rule(new_descriptor);
        // font-kit uses the older core-text wrappers. Borrow the same CF objects
        // for the generated API, then transfer its create-rule ownership back.
        let generated_font = &*native_font
            .as_concrete_TypeRef()
            .cast::<objc2_core_text::CTFont>();
        let descriptor = &*new_descriptor
            .as_concrete_TypeRef()
            .cast::<objc2_core_text::CTFontDescriptor>();
        let new_font = generated_font.copy_with_attributes(0.0, std::ptr::null(), Some(descriptor));
        let new_font = CTFont::wrap_under_create_rule(
            objc2_core_foundation::CFRetained::into_raw(new_font)
                .as_ptr()
                .cast(),
        );
        *font = font_kit::font::Font::from_native_font(&new_font);

        Ok(())
    }
}

fn font_attributes(
    features: &FontFeatures,
    fallbacks: Option<&FontFallbacks>,
    font: Option<&CTFont>,
) -> CFDictionary<CFString, CFType> {
    unsafe {
        let mut keys = vec![kCTFontFeatureSettingsAttribute];
        let mut values = vec![generate_feature_array(features)];
        if let Some(fallbacks) = fallbacks
            && !fallbacks.fallback_list().is_empty()
            && let Some(font) = font
        {
            keys.push(kCTFontCascadeListAttribute);
            values.push(generate_fallback_array(fallbacks, font));
        }
        let attrs = CFDictionaryCreate(
            kCFAllocatorDefault,
            keys.as_ptr() as _,
            values.as_ptr() as _,
            keys.len() as isize,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );

        for value in &values {
            CFRelease(*value as _);
        }

        CFDictionary::wrap_under_create_rule(attrs)
    }
}

fn generate_feature_array(features: &FontFeatures) -> CFMutableArrayRef {
    unsafe {
        let feature_array = CFArrayCreateMutable(kCFAllocatorDefault, 0, &kCFTypeArrayCallBacks);
        for (tag, value) in features.tag_value_list() {
            let keys = [
                kCTFontOpenTypeFeatureTag as *const _,
                kCTFontOpenTypeFeatureValue as *const _,
            ];
            let tag = CFString::new(tag);
            let value = CFNumber::from(*value as i32);
            let values = [tag.as_CFTypeRef(), value.as_CFTypeRef()];
            let dict = CFDictionaryCreate(
                kCFAllocatorDefault,
                &keys as *const _ as _,
                &values as *const _ as _,
                2,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            CFArrayAppendValue(feature_array, dict as _);
            CFRelease(dict as _);
        }
        feature_array
    }
}

fn generate_fallback_array(fallbacks: &FontFallbacks, font: &CTFont) -> CFMutableArrayRef {
    unsafe {
        let symbolic_traits = font.symbolic_traits();
        let all_traits = font.all_traits();

        let fallback_array = CFArrayCreateMutable(kCFAllocatorDefault, 0, &kCFTypeArrayCallBacks);
        for user_fallback in fallbacks.fallback_list() {
            let name = CFString::from(user_fallback.as_str());

            let traits_keys = [kCTFontWeightTrait, kCTFontSlantTrait];
            let weight_value = CFNumber::from(all_traits.normalized_weight());
            let slant_value = CFNumber::from(if (symbolic_traits & kCTFontItalicTrait) != 0 {
                1.0
            } else {
                0.0
            });
            let traits_values = [weight_value.as_CFTypeRef(), slant_value.as_CFTypeRef()];
            let traits = CFDictionaryCreate(
                kCFAllocatorDefault,
                &traits_keys as *const _ as _,
                &traits_values as *const _ as _,
                traits_keys.len() as isize,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            drop(weight_value);
            drop(slant_value);

            let attr_keys = [kCTFontFamilyNameAttribute, kCTFontTraitsAttribute];
            let attr_values = [name.as_CFTypeRef(), traits as _];
            let attrs = CFDictionaryCreate(
                kCFAllocatorDefault,
                &attr_keys as *const _ as _,
                &attr_values as *const _ as _,
                attr_keys.len() as isize,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            );
            CFRelease(traits as _);

            let fallback_desc = CTFontDescriptorCreateWithAttributes(attrs);
            CFRelease(attrs as _);

            CFArrayAppendValue(fallback_array, fallback_desc as _);
            CFRelease(fallback_desc as _);
        }

        append_system_fallbacks(fallback_array, font);
        fallback_array
    }
}

fn append_system_fallbacks(fallback_array: CFMutableArrayRef, font: &CTFont) {
    unsafe {
        let preferred_languages: CFArray<CFString> =
            CFArray::wrap_under_create_rule(CFLocaleCopyPreferredLanguages());

        let default_fallbacks = cascade_list_for_languages(font, &preferred_languages);

        for desc in default_fallbacks
            .iter()
            .filter(|desc| desc.font_path().is_some())
        {
            CFArrayAppendValue(fallback_array, desc.as_concrete_TypeRef() as _);
        }
    }
}

#[cfg(feature = "test-support")]
#[allow(missing_docs)]
pub(crate) mod fastab_resource_fixtures {
    use super::*;
    use core_foundation::{array::CFArrayRef, string::CFStringRef};
    use std::sync::Arc;

    fn array_attribute<T>(
        attributes: &CFDictionary<CFString, CFType>,
        key: CFStringRef,
    ) -> CFArray<T> {
        let value = attributes.get(key);
        assert!(value.instance_of::<CFArray>());
        unsafe { CFArray::wrap_under_get_rule(value.as_CFTypeRef() as CFArrayRef) }
    }

    fn feature_values(features: &CFArray<CFDictionary<CFString, CFType>>) -> Vec<(String, i32)> {
        features
            .iter()
            .map(|feature| unsafe {
                let tag_key = kCTFontOpenTypeFeatureTag as *const _ as CFStringRef;
                let value_key = kCTFontOpenTypeFeatureValue as *const _ as CFStringRef;
                let tag = feature
                    .get(tag_key)
                    .downcast::<CFString>()
                    .unwrap()
                    .to_string();
                let value = feature
                    .get(value_key)
                    .downcast::<CFNumber>()
                    .unwrap()
                    .to_i32()
                    .unwrap();
                (tag, value)
            })
            .collect()
    }

    pub fn empty_feature_array_has_no_abandoned_create_retain() {
        for _ in 0..32 {
            let attributes = font_attributes(&FontFeatures::default(), None, None);
            let features: CFArray<CFDictionary<CFString, CFType>> =
                array_attribute(&attributes, unsafe { kCTFontFeatureSettingsAttribute });
            assert!(features.is_empty());
            drop(attributes);
            // This uniquely-created mutable array has not been sent to
            // CoreText. The test's borrowed-then-retained handle is its only
            // remaining owner; an abandoned builder +1 makes this two.
            assert_eq!(features.retain_count(), 1);
        }
    }

    pub fn feature_and_fallback_arrays_outlive_inputs_without_extra_retains() {
        let font = core_text::font::new_from_name("Helvetica", 12.0).unwrap();
        let attributes = font_attributes(
            &FontFeatures(Arc::new(vec![("calt".into(), 0), ("liga".into(), 1)])),
            Some(&FontFallbacks::from_fonts(vec![
                "Menlo".into(),
                "Helvetica".into(),
            ])),
            Some(&font),
        );
        let features = array_attribute(&attributes, unsafe { kCTFontFeatureSettingsAttribute });
        let fallbacks: CFArray<CTFontDescriptor> =
            array_attribute(&attributes, unsafe { kCTFontCascadeListAttribute });
        drop(attributes);

        assert_eq!(features.retain_count(), 1);
        assert_eq!(fallbacks.retain_count(), 1);
        assert_eq!(
            feature_values(&features),
            [("calt".into(), 0), ("liga".into(), 1)]
        );
        let names = fallbacks
            .iter()
            .map(|font| font.family_name())
            .collect::<Vec<_>>();
        assert_eq!(names[..2], ["Menlo", "Helvetica"]);
        assert!(
            names.len() > 2,
            "the system cascade must follow the requested fallbacks: {names:?}"
        );
    }

    pub fn native_font_keeps_requested_features_after_attribute_owners_drop() {
        let native = core_text::font::new_from_name("Helvetica", 12.0).unwrap();
        // The native handle is a live CTFont created immediately above.
        let mut font = unsafe { FontKitFont::from_native_font(&native) };
        apply_features_and_fallbacks(
            &mut font,
            &FontFeatures(Arc::new(vec![("liga".into(), 0)])),
            None,
        )
        .unwrap();

        let attributes = font.native_font().copy_descriptor().attributes();
        let features = array_attribute(&attributes, unsafe { kCTFontFeatureSettingsAttribute });
        assert_eq!(feature_values(&features), [("liga".into(), 0)]);
    }
}
