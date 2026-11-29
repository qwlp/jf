use gpui::*;
pub struct Icons;
impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<std::borrow::Cow<'static, [u8]>>> {
        Ok(match path {
            "chevron-right" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/chevron-right.svg").as_slice(),
            )),
            "chevron-down" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/chevron-down.svg").as_slice(),
            )),
            "list" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/list.svg").as_slice(),
            )),
            "object" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/object.svg").as_slice(),
            )),

            "folder" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/folder.svg").as_slice(),
            )),
            "back" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/back.svg").as_slice(),
            )),
            "up" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/up.svg").as_slice(),
            )),
            "home" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/home.svg").as_slice(),
            )),
            "search" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/search.svg").as_slice(),
            )),

            "play" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/play.svg").as_slice(),
            )),
            "pause" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/pause.svg").as_slice(),
            )),
            "stop" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/stop.svg").as_slice(),
            )),
            "over" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/over.svg").as_slice(),
            )),
            "into" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/into.svg").as_slice(),
            )),
            "out" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/out.svg").as_slice(),
            )),
            "code" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/code.svg").as_slice(),
            )),
            "stack" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/stack.svg").as_slice(),
            )),
            "terminal" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/terminal.svg").as_slice(),
            )),
            "settings" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/settings.svg").as_slice(),
            )),
            "refresh" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/refresh.svg").as_slice(),
            )),
            "plus" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/plus.svg").as_slice(),
            )),
            "close" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/close.svg").as_slice(),
            )),
            "file" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/file.svg").as_slice(),
            )),
            "eye" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/eye.svg").as_slice(),
            )),
            "link" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/link.svg").as_slice(),
            )),
            "bug" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/bug.svg").as_slice(),
            )),
            "target" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/target.svg").as_slice(),
            )),
            "lock" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/lock.svg").as_slice(),
            )),
            "versions" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/versions.svg").as_slice(),
            )),
            "line-step" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/line-step.svg").as_slice(),
            )),
            "return-code" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/return-code.svg").as_slice(),
            )),
            "breakpoint" => Some(std::borrow::Cow::Borrowed(
                include_bytes!("../assets/breakpoint.svg").as_slice(),
            )),
            _ => None,
        })
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}
pub fn icon(name: &str) -> Svg {
    svg().path(name.to_owned()).size(px(17.)).flex_shrink_0()
}
