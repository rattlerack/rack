//! The end-to-end gates of specification section 14, through the rack this repository builds.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with
//! INIT_COMMAND, it runs the init. Otherwise it runs the gates its arguments name, by substring,
//! or exactly with --exact. rack_e2e's documentation says what each environment variable gives:
//!
//! - `embeds_the_fixture_root` runs anywhere, with `RACK_E2E_RACK`;
//! - `consumer_over_https` and `rack_updates_itself_over_https` need the fixture origin's names on the loopback too, and its port 443;
//! - `older_racks_read_the_catalog_alone` needs those names and that port, and older racks in `RACK_E2E_OLDER_RACKS`;
//! - `a_can_of_a_later_rack_stops_nothing` needs those names, that port and `RACK_E2E_RACK`;
//! - `older_racks_build_as_before` and `older_racks_do_the_same_beside_what_is_new` need all that, and a supported host with the real toolchain;
//! - `published_cans_take_another_toolchain` needs a second real toolchain too, in `RACK_E2E_ARCHIVE_BEFORE`;
//! - `verify_keeps_the_proof_files` needs a host with 20 GiB of memory, and is skipped on a smaller one;
//! - `several_builds_keep_the_proof_files` needs that and a toolchain whose rules can;
//! - `rattle_checks_the_kept_proof_files_again` needs such a host and Rattle's source and the antt-core built from it too;
//! - `a_program_for_the_whole_computer_makes_user_namespaces` changes the host, by sudo: it runs only with `RACK_E2E_SUDO`, on a machine to be thrown away;
//! - the others build with the real toolchain on a supported host, and are skipped elsewhere.

mod build_scripts;
mod consumer;
mod editor;
mod failures;
mod libraries;
mod measures;
mod old_catalog;
mod older_racks;
mod pre_releases;
mod programs;
mod projects;
mod proof_files;
mod proof_results;
mod publication;
mod rules;
mod seeds;
mod several;
mod skills;
mod t01;
mod terminal;
mod test_dependencies;
mod updates;
mod workspace;

use rack_registrytest::{Test, run_tests};

fn main() {
    #[cfg(target_os = "linux")]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some(rack_bazel::INIT_COMMAND) {
            std::process::exit(rack_bazel::init(&args[2..]));
        }
    }
    let tests: [Test; 38] = [
        ("embeds_the_fixture_root", consumer::embeds_the_fixture_root),
        ("consumer_over_https", consumer::consumer_over_https),
        ("a_toolchains_rules_and_libraries_are_those_rack_knows", rules::a_toolchains_rules_and_libraries_are_those_rack_knows),
        ("each_library_is_given_to_the_crate_that_names_it", libraries::each_library_is_given_to_the_crate_that_names_it),
        ("rack_updates_itself_over_https", updates::rack_updates_itself_over_https),
        ("t01_toolchain_at_two_places", t01::t01_toolchain_at_two_places),
        ("t03_to_t06_projects", projects::t03_to_t06_projects),
        ("a_workspace_builds_from_one_lock", workspace::a_workspace_builds_from_one_lock),
        ("cans_of_the_tests_are_spared_to_a_user", test_dependencies::cans_of_the_tests_are_spared_to_a_user),
        ("a_build_script_writes_source_that_is_proved", build_scripts::a_build_script_writes_source_that_is_proved),
        ("a_build_script_compiles_c_that_the_program_calls", build_scripts::a_build_script_compiles_c_that_the_program_calls),
        ("a_can_with_c_and_a_build_script_is_used", build_scripts::a_can_with_c_and_a_build_script_is_used),
        ("a_can_starts_programs_for_a_script_and_for_a_program", build_scripts::a_can_starts_programs_for_a_script_and_for_a_program),
        ("a_library_has_one_owner_who_tells_of_it", build_scripts::a_library_has_one_owner_who_tells_of_it),
        ("a_pre_release_is_added_locked_and_built", pre_releases::a_pre_release_is_added_locked_and_built),
        ("a_package_has_several_programs", several::a_package_has_several_programs),
        ("a_package_of_several_programs_is_published_and_installed", programs::a_package_of_several_programs_is_published_and_installed),
        ("a_package_is_installed_with_what_its_script_leaves", several::a_package_is_installed_with_what_its_script_leaves),
        ("a_program_for_the_whole_computer_makes_user_namespaces", several::a_program_for_the_whole_computer_makes_user_namespaces),
        ("proof_results_are_reused", proof_results::proof_results_are_reused),
        ("verify_keeps_the_proof_files", proof_files::verify_keeps_the_proof_files),
        ("several_builds_keep_the_proof_files", proof_files::several_builds_keep_the_proof_files),
        ("rattle_checks_the_kept_proof_files_again", proof_files::rattle_checks_the_kept_proof_files_again),
        ("a_failure_says_what_failed_and_where", failures::a_failure_says_what_failed_and_where),
        ("what_the_skills_say_holds_on_the_toolchain", skills::what_the_skills_say_holds_on_the_toolchain),
        ("an_editor_is_told_what_a_check_finds", editor::an_editor_is_told_what_a_check_finds),
        ("a_real_build_is_seen_told_and_cancelled", terminal::a_real_build_is_seen_told_and_cancelled),
        ("a_year_old_catalog_stops_nothing", old_catalog::a_year_old_catalog_stops_nothing),
        ("older_racks_read_the_catalog_alone", older_racks::older_racks_read_the_catalog_alone),
        ("a_can_of_a_later_rack_stops_nothing", older_racks::a_can_of_a_later_rack_stops_nothing),
        ("older_racks_build_as_before", older_racks::older_racks_build_as_before),
        ("older_racks_do_the_same_beside_what_is_new", older_racks::older_racks_do_the_same_beside_what_is_new),
        ("t07_publication", publication::t07_publication),
        ("a_program_is_published_and_installed", programs::a_program_is_published_and_installed),
        ("a_library_with_c_is_published_and_used", programs::a_library_with_c_is_published_and_used),
        ("seeds_and_the_example", seeds::seeds_and_the_example),
        ("published_cans_take_another_toolchain", seeds::published_cans_take_another_toolchain),
        ("measures", measures::measures),
    ];
    run_tests(&tests);
}
