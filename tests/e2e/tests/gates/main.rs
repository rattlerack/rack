//! The end-to-end gates of specification section 14, through the rack this repository builds.
//!
//! The test binary is the sandbox's init too, as rack's executable is: started with
//! INIT_COMMAND, it runs the init. Otherwise it runs the gates its arguments name, by substring,
//! or exactly with --exact. rack_e2e's documentation says what each environment variable gives:
//!
//! - `embeds_the_fixture_root` runs anywhere, with `RACK_E2E_RACK`;
//! - `consumer_over_https` and `rack_updates_itself_over_https` need the fixture origin's names on the loopback too, and its port 443;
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
mod measures;
mod old_catalog;
mod programs;
mod projects;
mod proof_files;
mod proof_results;
mod publication;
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
    let tests: [Test; 26] = [
        ("embeds_the_fixture_root", consumer::embeds_the_fixture_root),
        ("consumer_over_https", consumer::consumer_over_https),
        ("rack_updates_itself_over_https", updates::rack_updates_itself_over_https),
        ("t01_toolchain_at_two_places", t01::t01_toolchain_at_two_places),
        ("t03_to_t06_projects", projects::t03_to_t06_projects),
        ("a_workspace_builds_from_one_lock", workspace::a_workspace_builds_from_one_lock),
        ("cans_of_the_tests_are_spared_to_a_user", test_dependencies::cans_of_the_tests_are_spared_to_a_user),
        ("a_build_script_writes_source_that_is_proved", build_scripts::a_build_script_writes_source_that_is_proved),
        ("a_build_script_compiles_c_that_the_program_calls", build_scripts::a_build_script_compiles_c_that_the_program_calls),
        ("a_can_with_c_and_a_build_script_is_used", build_scripts::a_can_with_c_and_a_build_script_is_used),
        ("a_program_starts_those_that_it_is_installed_with", several::a_program_starts_those_that_it_is_installed_with),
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
        ("t07_publication", publication::t07_publication),
        ("a_program_is_published_and_installed", programs::a_program_is_published_and_installed),
        ("seeds_and_the_example", seeds::seeds_and_the_example),
        ("published_cans_take_another_toolchain", seeds::published_cans_take_another_toolchain),
        ("measures", measures::measures),
    ];
    run_tests(&tests);
}
