// The fixtures exercise private GPUI paths. GPUI is a vendored dependency,
// so run them through this workspace crate's existing test-support dependency.
use gpui::{TestAppContext, fastab_resource_fixtures as core_fixtures};
#[cfg(target_os = "macos")]
use gpui_platform_apple::fastab_resource_fixtures as apple_fixtures;
#[cfg(target_os = "macos")]
use gpui_platform_macos::fastab_resource_fixtures as macos_fixtures;

#[cfg(target_os = "macos")]
#[test]
fn native_menu_actions_retire_without_reusing_tags_or_disturbing_dock() {
    macos_fixtures::native_menu_actions_retire_without_reusing_tags_or_disturbing_dock();
}

#[cfg(target_os = "macos")]
#[test]
fn native_menu_action_owners_release_on_replacement_and_retirement() {
    macos_fixtures::native_menu_action_owners_release_on_replacement_and_retirement();
}

#[cfg(target_os = "macos")]
#[test]
fn copied_input_source_releases_its_owned_reference() {
    macos_fixtures::copied_input_source_is_released_after_metadata_reads_and_failures();
}

#[cfg(target_os = "macos")]
#[test]
fn empty_font_feature_array_has_no_abandoned_reference() {
    apple_fixtures::empty_feature_array_has_no_abandoned_create_retain();
}

#[cfg(target_os = "macos")]
#[test]
fn font_attributes_keep_values_alive_without_extra_array_references() {
    apple_fixtures::feature_and_fallback_arrays_outlive_inputs_without_extra_retains();
}

#[cfg(target_os = "macos")]
#[test]
fn native_font_keeps_requested_features() {
    apple_fixtures::native_font_keeps_requested_features_after_attribute_owners_drop();
}

#[cfg(target_os = "macos")]
#[test]
fn native_layout_scratch_retires_without_changing_fonts_or_layout() {
    apple_fixtures::native_text_scratch_retires_without_changing_fonts_or_layout();
}

#[cfg(target_os = "macos")]
#[test]
fn native_font_families_keep_only_selected_faces_loaded() {
    apple_fixtures::native_font_families_materialize_only_selected_faces();
}

#[cfg(target_os = "macos")]
#[test]
fn system_font_enumeration_stops_after_first_exact_match() {
    apple_fixtures::system_font_enumeration_stops_after_first_exact_match();
}

#[cfg(target_os = "macos")]
#[test]
fn deferred_font_candidates_preserve_matching_and_fallback_precedence() {
    apple_fixtures::deferred_font_candidates_preserve_matching_and_fallback_precedence();
}

#[cfg(target_os = "macos")]
#[test]
fn materialized_font_candidates_release_descriptors() {
    apple_fixtures::materialized_font_candidates_release_descriptors();
}

#[cfg(target_os = "macos")]
#[test]
fn failed_font_family_load_keeps_registered_state_unchanged() {
    apple_fixtures::failed_font_family_load_keeps_registered_state_unchanged();
}

#[cfg(target_os = "macos")]
#[test]
fn native_font_descriptors_keep_attributes_and_shaping() {
    apple_fixtures::native_font_descriptors_preserve_attributes_and_shaping();
}

#[cfg(target_os = "macos")]
#[test]
fn native_fallback_keeps_candidate_precedence_and_font_ids() {
    apple_fixtures::native_fallback_preserves_candidate_precedence_and_font_ids();
}

#[cfg(target_os = "macos")]
#[test]
fn generated_metal_shader_excludes_host_ffi() {
    apple_fixtures::generated_shader_bindings_exclude_host_ffi();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal-capable macOS host"]
fn metal_surface_cache_borrows_the_device() {
    apple_fixtures::surface_cache_creation_borrows_device_on_success_and_error();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a Metal-capable macOS host"]
fn metal_surface_cache_is_lazy_and_releases_its_owner() {
    apple_fixtures::surface_cache_initializes_lazily_reuses_and_releases_its_owner();
}

#[test]
fn arena_retirement_preserves_live_elements() {
    core_fixtures::retirement_refuses_live_elements_without_dropping_or_invalidating_them();
}

#[test]
fn arena_retirement_releases_backing_and_can_allocate_again() {
    core_fixtures::retirement_releases_all_chunks_and_metadata_and_reallocates_lazily();
}

#[test]
#[should_panic(expected = "attempted to dereference an ArenaRef after its Arena was cleared")]
fn arena_retirement_cannot_revive_a_stale_box() {
    core_fixtures::retired_and_reallocated_storage_does_not_revive_an_old_box();
}

#[gpui::test]
fn window_and_entity_lifetimes_retire_only_their_tracking(cx: &mut TestAppContext) {
    core_fixtures::closing_windows_and_retiring_reads_remove_only_their_entity_tracking(cx);
}

#[gpui::test]
fn idle_release_handles_arena_borrows_and_reopening(cx: &mut TestAppContext) {
    core_fixtures::idle_cache_release_skips_borrowed_arena_then_retires_and_rebuilds_on_draw(cx);
}

#[gpui::test]
fn idle_release_preserves_another_apps_live_element(cx: &mut TestAppContext) {
    core_fixtures::idle_app_cannot_retire_another_apps_live_element_on_the_same_thread(cx);
}
