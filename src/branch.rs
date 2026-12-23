//! The name of a working run's branch, from the project's template.

use crate::projects::run_command;

pub const DEFAULT_TEMPLATE: &str = "{kind}/{id}-{slug}";
const LONGEST_SLUG: usize = 50;

pub fn name(template: &str, kind: &str, number: i64, title: &str, user: &str) -> String {
    template
        .replace("{kind}", kind)
        .replace("{id}", &number.to_string())
        .replace("{slug}", &slug(title))
        .replace("{user}", &user.trim().to_lowercase().replace(' ', "-"))
}

/// Whole words of the title, as many as fit.
fn slug(title: &str) -> String {
    let title = title.to_lowercase();
    let words = title.split(|c: char| !c.is_ascii_alphanumeric());
    let mut slug = String::new();
    for word in words.filter(|w| !w.is_empty()) {
        if !slug.is_empty() {
            if slug.len() + 1 + word.len() > LONGEST_SLUG {
                break;
            }
            slug.push('-');
        }
        slug.extend(word.chars().take(LONGEST_SLUG));
    }
    if slug.is_empty() {
        slug = "work-item".into();
    }
    slug
}

/// `Err` says what the dev has to change.
pub async fn check(template: &str) -> Result<(), String> {
    let example = name(template, "feat", 1, "title", "user");
    if example.contains(['{', '}']) {
        return Err("The branch name template takes {kind}, {id}, {slug} and {user} only".into());
    }
    run_command("git", &["check-ref-format", "--branch", &example])
        .await
        .map(drop)
        .map_err(|_| format!("The branch name template gives {example:?}, which git refuses"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_takes_the_facts_of_the_work_item_and_the_dev() {
        let named = |template| name(template, "fix", 44, "Crash: it's  *broken*!", "Ann Lee\n");
        assert_eq!(named(DEFAULT_TEMPLATE), "fix/44-crash-it-s-broken");
        assert_eq!(named("{user}/{id}"), "ann-lee/44");
    }

    #[test]
    fn a_slug_ends_at_a_whole_word_and_is_never_empty() {
        let long = "Working run to a draft pull request for every seed in the bag";
        assert_eq!(
            slug(long),
            "working-run-to-a-draft-pull-request-for-every-seed"
        );
        assert_eq!(slug("Đặt"), "t");
        assert_eq!(slug("修正"), "work-item");
    }
}
