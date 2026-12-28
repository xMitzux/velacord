use phoenix_runtime::CommandOutcome;
use plugin_harness::with_plugin;

#[test]
fn works_out_a_sum_with_brackets_and_powers() {
   with_plugin(|app| {
      assert_eq!(app.command("calc", "12*(3+4)"), CommandOutcome::Nothing);
      assert_eq!(app.command("calc", "2^10+1000000"), CommandOutcome::Nothing);

      let toasts = app.toasts();
      assert_eq!(toasts.len(), 2, "{toasts:?}");
      assert!(toasts[0].contains("84"), "{toasts:?}");
      assert!(toasts[1].contains("1 001 024"), "{toasts:?}");
   });
}

#[test]
fn explains_a_calculation_without_an_answer() {
   with_plugin(|app| {
      assert_eq!(app.command("calc", "sqrt(-1)"), CommandOutcome::Nothing);
      assert_eq!(app.toasts(), ["That has no answer in real numbers"]);
   });
}
