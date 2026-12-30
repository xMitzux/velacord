use phoenix_sigs::{
   Found,
   locate::commands::{
      CommandChoices,
      CommandCode,
      CommandRunner,
      CommandTable,
      OptionShape,
      entry,
   },
};

use crate::host::WORD;

pub const TEXT: usize = 3 * WORD;
pub const ACTION: usize = 5 * WORD;

pub fn check(
   table: &CommandTable,
   code: &CommandCode,
   run: &CommandRunner,
   layout: Option<&OptionShape>,
   choices: Option<&CommandChoices>,
) -> Found<()> {
   if !code.command.size.is_multiple_of(WORD) || code.command.id_at + TEXT > code.command.size {
      return Err(format!(
         "a command takes {:#x} bytes, too few for an id at {:#x}",
         code.command.size, code.command.id_at
      ));
   }
   let last_field =
      (table.field.key_at + (entry::FLAGS + 1) * WORD).max(table.field.name_at + 2 * WORD);
   if last_field > table.rows.stride {
      return Err(format!(
         "{:#x} bytes are too few for the fields of a command",
         table.rows.stride
      ));
   }
   let action = if run.result.tag_for_ok.is_some() {
      WORD
   } else {
      0
   };
   if action + ACTION > run.result.size {
      return Err(format!(
         "a result of {:#x} bytes ends before its action at {action:#x}",
         run.result.size
      ));
   }
   match (choices, layout) {
      (Some(choices), _) if !holds_choices(choices) => {
         Err(format!(
            "no choices inside the converted options: {choices:x?}"
         ))
      },
      (Some(choices), Some(layout)) if !holds_bounds(choices.option.size, layout) => {
         Err(format!(
            "{:#x} bytes of converted options are too few for {layout:x?}",
            choices.option.size
         ))
      },
      _ => Ok(()),
   }
}

const fn holds_choices(choices: &CommandChoices) -> bool {
   choices.option.choices_at + TEXT <= choices.option.size
      && choices.choice.value_at + TEXT <= choices.choice.size
      && 7 * WORD <= choices.choice.size
}

fn holds_bounds(option_size: usize, layout: &OptionShape) -> bool {
   let values = [
      (layout.value.min, 8),
      (layout.value.max, 8),
      (layout.length.min, 4),
      (layout.length.max, 4),
   ];
   let ends = values
      .into_iter()
      .flat_map(|(bound, size)| [bound.at + usize::from(bound.width), bound.value_at() + size]);
   ends
      .chain([layout.types_at + TEXT])
      .all(|end| end <= option_size)
}

#[cfg(test)]
pub mod tests {
   use phoenix_sigs::locate::commands::{
      Bound,
      Callee,
      ChoiceRecord,
      Clear,
      CommandRecord,
      Converter,
      EntryFields,
      ListLayout,
      Matcher,
      OptionRecord,
      ResultShape,
      Rows,
      Span,
   };

   use super::*;

   const NOWHERE: Callee = Callee {
      at:     0,
      out_x8: false,
   };

   pub const fn choices() -> CommandChoices {
      CommandChoices {
         pushes: Vec::new(),
         list:   ListLayout {
            indirect: false,
            len_at:   8,
            first_at: 0x10,
         },
         option: OptionRecord {
            size:       0x128,
            choices_at: 0x50,
         },
         choice: ChoiceRecord {
            size:     0x60,
            value_at: 0x48,
         },
      }
   }

   pub const fn bounds() -> OptionShape {
      const fn bound(at: usize, width: u8) -> Bound {
         Bound { at, width }
      }
      OptionShape {
         value:      Span {
            min: bound(0, 8),
            max: bound(0x10, 8),
         },
         length:     Span {
            min: bound(0x20, 4),
            max: bound(0x28, 4),
         },
         types_at:   0x30,
         number_tag: (1 << 63) + 1,
      }
   }

   const TABLE: CommandTable = CommandTable {
      rows:   Rows {
         start:  0,
         count:  17,
         stride: 0x60,
      },
      field:  EntryFields {
         name_at: 0,
         key_at:  0x10,
      },
      shrug:  0,
      names:  Vec::new(),
      copies: Vec::new(),
   };
   const CODE: CommandCode = CommandCode {
      collect: NOWHERE,
      convert: Converter {
         call:        NOWHERE,
         takes_state: true,
      },
      matcher: Matcher {
         call:       NOWHERE,
         extra_args: false,
      },
      by_id:   NOWHERE,
      command: CommandRecord {
         size:  0x238,
         id_at: 0x190,
      },
   };
   const RUN: CommandRunner = CommandRunner {
      execute: NOWHERE,
      runner:  NOWHERE,
      clear:   Clear::Direct(0),
      result:  ResultShape {
         size:       0x38,
         tag_for_ok: None,
      },
   };

   #[test]
   fn the_known_layouts_fit() {
      let fits = check(&TABLE, &CODE, &RUN, Some(&bounds()), Some(&choices()));
      assert_eq!(fits, Ok(()));
      assert_eq!(check(&TABLE, &CODE, &RUN, None, None), Ok(()));
   }

   #[test]
   fn a_command_has_to_hold_its_id() {
      for code in [
         CommandCode {
            command: CommandRecord {
               id_at: 0x230,
               ..CODE.command
            },
            ..CODE
         },
         CommandCode {
            command: CommandRecord {
               size: 0x23C,
               ..CODE.command
            },
            ..CODE
         },
      ] {
         assert!(check(&TABLE, &code, &RUN, None, None).is_err());
      }
   }

   #[test]
   fn a_table_entry_has_to_hold_its_fields() {
      for table in [
         CommandTable {
            rows: Rows {
               stride: 0x40,
               ..TABLE.rows
            },
            ..TABLE
         },
         CommandTable {
            field: EntryFields {
               name_at: 0x58,
               ..TABLE.field
            },
            ..TABLE
         },
      ] {
         assert!(check(&table, &CODE, &RUN, None, None).is_err());
      }
   }

   #[test]
   fn a_tagged_result_needs_one_more_word() {
      let run = |result_size, tag_for_ok| {
         CommandRunner {
            result: ResultShape {
               size: result_size,
               tag_for_ok,
            },
            ..RUN
         }
      };
      let tag = Some(u64::MAX - 1);
      assert_eq!(check(&TABLE, &CODE, &run(ACTION, None), None, None), Ok(()));
      assert!(check(&TABLE, &CODE, &run(ACTION, tag), None, None).is_err());
      let enough = run(ACTION + WORD, tag);
      assert_eq!(check(&TABLE, &CODE, &enough, None, None), Ok(()));
   }

   #[test]
   fn options_have_to_hold_choices_and_bounds() {
      let wide = OptionShape {
         types_at: 0x120,
         ..bounds()
      };
      assert!(check(&TABLE, &CODE, &RUN, Some(&wide), Some(&choices())).is_err());
      for wrong in [
         CommandChoices {
            option: OptionRecord {
               choices_at: 0x118,
               ..choices().option
            },
            ..choices()
         },
         CommandChoices {
            choice: ChoiceRecord {
               value_at: 0x50,
               ..choices().choice
            },
            ..choices()
         },
         CommandChoices {
            choice: ChoiceRecord {
               size:     0x30,
               value_at: 0,
            },
            ..choices()
         },
      ] {
         assert!(check(&TABLE, &CODE, &RUN, None, Some(&wrong)).is_err());
      }
   }
}
