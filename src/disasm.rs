use super::*;
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub class: String,
    pub method: String,
    pub line: usize,
    pub bci: Option<u32>,
}
impl Location {
    pub fn from_stack(text: &str, frame: usize) -> Option<Self> {
        text.lines().find_map(|line| {
            let rest = line.trim().strip_prefix(&format!("[{frame}] "))?;
            let (function, position) = rest.split_once(" (")?;
            let (class, method) = function.rsplit_once('.')?;
            let (source, pc) = position.split_once("), pc = ")?;
            let line = source.rsplit_once(':')?.1.parse().ok()?;
            let bci = pc.trim().parse().ok();
            Some(Self {
                class: class.into(),
                method: method.into(),
                line,
                bci,
            })
        })
    }
    pub fn parse(text: &str) -> Option<Self> {
        text.lines().find_map(|line| {
            let (_, rest) = line.split_once("\", ")?;
            let (function, position) = rest.split_once(", line=")?;
            let (class, method) = function.trim_end_matches("()").rsplit_once('.')?;
            let line = position.split_whitespace().next()?.parse().ok()?;
            let bci = position
                .split("bci=")
                .nth(1)
                .and_then(|v| v.split_whitespace().next())
                .and_then(|v| v.parse().ok());
            Some(Self {
                class: class.into(),
                method: method.into(),
                line,
                bci,
            })
        })
    }
}
#[derive(Default, Clone)]
pub struct Listing {
    pub rows: Vec<Instruction>,
    methods: Vec<Method>,
}
#[derive(Clone)]
pub struct Instruction {
    pub text: String,
    pub offset: Option<u32>,
}
#[derive(Default, Clone)]
struct Method {
    name: String,
    instructions: Vec<(u32, usize)>,
    lines: Vec<(usize, u32)>,
}
impl Listing {
    pub fn parse(class: &str, text: &str) -> Self {
        let mut result = Self::default();
        let simple = class.rsplit('.').next().unwrap_or(class);
        for line in text.lines() {
            let t = line.trim();
            if (t.contains('(')
                && t.ends_with(';')
                && !t.starts_with("//")
                && !t.starts_with(|c: char| c.is_ascii_digit()))
                || t == "static {};"
            {
                let signature = t
                    .split('(')
                    .next()
                    .unwrap_or(t)
                    .split_whitespace()
                    .last()
                    .unwrap_or("");
                let name = if t == "static {};" {
                    "<clinit>"
                } else if signature == class || signature == simple {
                    "<init>"
                } else {
                    signature
                };
                result.methods.push(Method {
                    name: name.into(),
                    ..Default::default()
                });
                result.rows.push(Instruction {
                    text: t.into(),
                    offset: None,
                });
                continue;
            }
            let Some(method) = result.methods.last_mut() else {
                continue;
            };
            if let Some(rest) = t.strip_prefix("line ") {
                if let Some((line, offset)) = rest.split_once(':') {
                    if let (Ok(line), Ok(offset)) = (line.trim().parse(), offset.trim().parse()) {
                        method.lines.push((line, offset));
                    }
                }
                continue;
            }
            if let Some((offset, instruction)) = t.split_once(':') {
                if let Ok(offset) = offset.parse::<u32>() {
                    let instruction = instruction.trim();
                    if instruction.starts_with(|c: char| c.is_ascii_alphabetic()) {
                        method.instructions.push((offset, result.rows.len()));
                        result.rows.push(Instruction {
                            offset: Some(offset),
                            text: instruction.into(),
                        });
                    }
                }
            }
        }
        if result.rows.is_empty() {
            result.rows = text
                .lines()
                .map(|l| Instruction {
                    offset: None,
                    text: l.into(),
                })
                .collect();
        }
        result
    }
    pub fn active_row(&self, location: &Location) -> Option<usize> {
        let candidates = self
            .methods
            .iter()
            .filter(|m| m.name == location.method)
            .collect::<Vec<_>>();
        // Source lines distinguish overloads; BCI selects the actual instruction, including loop back-edges.
        let method = candidates
            .iter()
            .copied()
            .find(|m| m.lines.iter().any(|(line, _)| *line == location.line))
            .or_else(|| (candidates.len() == 1).then(|| candidates[0]))?;
        let offset = location.bci.or_else(|| {
            method
                .lines
                .iter()
                .find(|(line, _)| *line == location.line)
                .map(|(_, offset)| *offset)
        })?;
        method
            .instructions
            .iter()
            .find(|(bci, _)| *bci == offset)
            .map(|(_, row)| *row)
    }
}
impl Debugger {
    pub fn apply_location(&mut self, location: Location) {
        let outer = location.class.split('$').next().unwrap_or(&location.class);
        if outer != self.source_class {
            let path = std::path::Path::new(&self.source_root)
                .join(format!("{}.java", outer.replace('.', "/")));
            if let Ok(source) = std::fs::read_to_string(&path) {
                self.source_lines = source
                    .lines()
                    .map(|l| l.replace('\t', "    ").into())
                    .collect();
                self.source = source;
                self.source_class = outer.into();
                self.source_path = path.to_string_lossy().into_owned();
                self.execution_motion = None;
                self.line_trail = None;
            }
        }
        self.current_line = Some(location.line);
        let class = location.class.clone();
        let line = location.line;
        let available = outer == self.source_class;
        self.current_location = Some(location);
        self.request_disassembly(&class);
        if available {
            self.follow_execution(line);
        }
    }
    pub fn request_disassembly(&mut self, class: &str) {
        self.wanted_disasm_class = class.into();
        if self.disasm_class == class && !self.listing.rows.is_empty() {
            self.sync_instruction();
            return;
        }
        if let Some(text) = self.disasm_cache.get(class).cloned() {
            self.install_disassembly(class, &text);
            return;
        }
        if !self.pending_disasm.contains(class) {
            self.pending_disasm.insert(class.into());
            backend::disassemble(
                self.disasm_classpath.clone(),
                class.into(),
                self.extra_tx.clone(),
            );
        }
    }
    pub fn install_disassembly(&mut self, class: &str, text: &str) {
        self.listing = Listing::parse(class, text);
        self.disasm_class = class.into();
        self.bytecode_row = None;
        self.bytecode_motion = None;
        self.sync_instruction();
    }
    pub fn sync_instruction(&mut self) {
        let Some(location) = &self.current_location else {
            self.bytecode_row = None;
            return;
        };
        if location.class != self.disasm_class {
            self.bytecode_row = None;
            return;
        }
        let row = self.listing.active_row(location);
        self.bytecode_row = row;
        if let Some(row) = row {
            let now = std::time::Instant::now();
            if let Some(t) = &mut self.bytecode_motion {
                if (t.value - row as f32).abs() < 14. {
                    t.retarget(row as f32, now);
                } else {
                    *t = Tween::new(row as f32);
                }
            } else {
                self.bytecode_motion = Some(Tween::new(row as f32));
            }
            let handle = self.bytecode_scroll.0.borrow().base_handle.clone();
            let height = f32::from(handle.bounds().size.height);
            let offset = f32::from(handle.offset().y);
            if height > 50. {
                let target = crate::motion::follow_offset(
                    row + 1,
                    self.listing.rows.len(),
                    height,
                    offset,
                    self.code_row_height(),
                );
                if (target - offset).abs() > 0.5 {
                    let mut t = Tween::new(offset);
                    t.retarget(target, now);
                    self.bytecode_scroll_motion = Some(t);
                }
            }
        }
    }
    pub(super) fn disassembly_pane(
        &mut self,
        _height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .child(
                div()
                    .h(px(29.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(self.theme.color("muted"))
                            .child("JVM bytecode"),
                    )
                    .child(div().flex_1())
                    .child(self.control(
                        "into",
                        if self.disasm_width > 430. {
                            "Instruction · Ctrl F11"
                        } else if self.disasm_width > 250. {
                            "Ctrl F11"
                        } else {
                            ""
                        },
                        "stepi",
                        cx,
                    ))
                    .child(self.control("refresh", "", "disasm", cx)),
            )
            .child(
                uniform_list(
                    "persistent-disassembly",
                    self.listing.rows.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, _| {
                        range
                            .map(|i| {
                                let instruction = &s.listing.rows[i];
                                let active = s.bytecode_row == Some(i);
                                let position = s
                                    .bytecode_motion
                                    .as_ref()
                                    .map(|t| t.value)
                                    .unwrap_or(i as f32);
                                let dy = (position - i as f32) * s.code_row_height();
                                let animated =
                                    s.bytecode_row.is_some() && dy.abs() < s.code_row_height();
                                div()
                                    .id(("instruction", i))
                                    .h(px(s.code_row_height()))
                                    .min_w(px(s.disasm_width))
                                    .relative()
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .bg(s.theme.color("background"))
                                    .when(animated, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .top(px(dy))
                                                .left_0()
                                                .w_full()
                                                .h(px(s.code_row_height()))
                                                .bg(s.theme.color("accent"))
                                                .opacity(0.12),
                                        )
                                    })
                                    .child(
                                        div().w(px(30.)).h_full().relative().flex_shrink_0().when(
                                            animated,
                                            |cell| {
                                                cell.child(
                                                    div()
                                                        .absolute()
                                                        .top(px(dy + 4. * s.text_zoom))
                                                        .left(px(7.))
                                                        .child(
                                                            s.icon("play")
                                                                .size(px(16. * s.text_zoom))
                                                                .text_color(
                                                                    s.theme.color("accent"),
                                                                ),
                                                        ),
                                                )
                                            },
                                        ),
                                    )
                                    .child(
                                        div()
                                            .w(px(55. * s.text_zoom))
                                            .flex_shrink_0()
                                            .text_color(s.theme.color(if active {
                                                "accent"
                                            } else {
                                                "muted"
                                            }))
                                            .child(
                                                instruction
                                                    .offset
                                                    .map(|v| format!("{v:>4}"))
                                                    .unwrap_or_default(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .pr_4()
                                            .whitespace_nowrap()
                                            .text_color(s.theme.color(
                                                if instruction.offset.is_none() {
                                                    "blue"
                                                } else {
                                                    "foreground"
                                                },
                                            ))
                                            .child(instruction.text.clone()),
                                    )
                            })
                            .collect()
                    }),
                )
                .text_size(px(14. * self.text_zoom))
                .track_scroll(self.bytecode_scroll.clone())
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .flex_1()
                .min_h_0()
                .border_1()
                .border_color(self.theme.color("selection"))
                .bg(self.theme.color("background")),
            )
            .child(
                div()
                    .h(px(22.))
                    .flex_shrink_0()
                    .px_2()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(self.theme.color("muted"))
                    .child(if let Some(location) = &self.current_location {
                        format!(
                            "{}::{}   BCI {}   ·   JVM bytecode",
                            location.class,
                            location.method,
                            location
                                .bci
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "unknown".into())
                        )
                    } else {
                        "JVM bytecode · follows the current stack location".into()
                    }),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn stack_pc_and_instruction_comments() {
        let loc =
            Location::from_stack("  [1] Demo.main (Demo.java:4), pc = 28\nmain[1] ", 1).unwrap();
        assert_eq!(loc.method, "main");
        assert_eq!(loc.bci, Some(28));
        let listing = Listing::parse(
            "Demo",
            "public static void main(java.lang.String[]);\n 20: invokedynamic #19 // InvokeDynamic #0:makeConcatWithConstants:(I)Ljava/lang/String;\n 28: iinc 2, 1\n LineNumberTable:\n line 4: 28\n",
        );
        assert_eq!(
            listing.rows[listing.active_row(&loc).unwrap()].offset,
            Some(28)
        );
    }
    #[::core::prelude::v1::test]
    fn overloaded_methods_use_source_tables() {
        let listing = Listing::parse(
            "Demo",
            "static int value(int);\n 0: iload_0\n 1: ireturn\n LineNumberTable:\n line 5: 0\n static long value(long);\n 0: lload_0\n 1: lreturn\n LineNumberTable:\n line 9: 0\n",
        );
        let l = Location {
            class: "Demo".into(),
            method: "value".into(),
            line: 9,
            bci: Some(1),
        };
        assert_eq!(
            listing.rows[listing.active_row(&l).unwrap()].text,
            "lreturn"
        );
    }
    #[::core::prelude::v1::test]
    fn maps_actual_bci_and_overloads() {
        let listing = Listing::parse(
            "Demo",
            "public static void main(java.lang.String[]);\n 9: iload_1\n 16: getstatic #1\n 28: iinc 2, 1\n LineNumberTable:\n line 5: 9\n line 6: 16\n line 4: 28\n static int square(int);\n 0: iload_0\n 1: imul\n LineNumberTable:\n line 11: 0\n",
        );
        let mut l =
            Location::parse("Step completed: \"thread=main\", Demo.main(), line=5 bci=9\nmain[1] ")
                .unwrap();
        assert_eq!(
            listing.rows[listing.active_row(&l).unwrap()].offset,
            Some(9)
        );
        l.line = 4;
        l.bci = Some(28);
        assert_eq!(
            listing.rows[listing.active_row(&l).unwrap()].offset,
            Some(28)
        );
        l.method = "square".into();
        l.line = 11;
        l.bci = Some(1);
        assert_eq!(
            listing.rows[listing.active_row(&l).unwrap()].offset,
            Some(1)
        );
    }
}
