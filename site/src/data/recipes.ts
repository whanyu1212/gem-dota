/**
 * The recipe cards on the home page. Each figure is quoted from its recipe page;
 * `source` is the exact sentence it comes from, and tests/home.test.ts checks
 * that the sentence is still on the page, so the home page can't drift from it.
 */
export interface RecipeCard {
  question: string;
  answer: string;
  /** The figure, highlighted in the answer. */
  figure: string;
  link: string;
  /** The Markdown file and the sentence in it that states the figure. */
  file: string;
  source: string;
}

export const RECIPE_CARDS: RecipeCard[] = [
  {
    question: "Where were the fights, and who got the kills?",
    answer: "161 fights where one side won the kill count were followed by a building or Roshan kill within 2 minutes — the fight winner took 117 of those 161.",
    figure: "117 of those 161",
    link: "/cookbook/fights",
    file: "cookbook/fights.md",
    source: "the side with more kills got 117 of those 161.",
  },
  {
    question: "Where did each team ward, and what could the wards see?",
    answer: "Inside live observer circles, enemy heroes were seen for 15,522 seconds and hidden for 6,854 (smoke excluded).",
    figure: "15,522 seconds",
    link: "/cookbook/wards",
    file: "cookbook/wards.md",
    source: "The warding team could see them for 15,522 of those seconds, and they were hidden for 6,854.",
  },
  {
    question: "What moved the gold and XP lead?",
    answer: "The side ahead in gold won 8 of the 9 matches — match 8856501050 (above) is the lone comeback.",
    figure: "8 of the 9 matches",
    link: "/cookbook/lead",
    file: "cookbook/lead.md",
    source: "The side ahead in gold won 8 of the 9 matches; 8856501050 is the other one.",
  },
];
