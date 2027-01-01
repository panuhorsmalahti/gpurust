// needs-unwind
// A destructor that runs during unwinding must not unwind itself: that ends the program.
// `resume_unwind` skips the check that panics do, so this relies on the landing pads.
struct Again(&'static str);

impl Drop for Again {
    fn drop(&mut self) {
        println!("dropping {}", self.0);
        std::panic::resume_unwind(Box::new(self.0));
    }
}

fn two() {
    let _a = Again("a");
    let _b = Again("b");
}

fn one() {
    let _a = Again("only");
}

fn main() {
    if std::env::args().len() > 1 {
        println!("{:?}", std::panic::catch_unwind(one).unwrap_err().downcast_ref::<&str>());
        println!("{:?}", std::panic::catch_unwind(two).is_err());
        println!("not reached");
        return;
    }
    // What the program says when it ends differs between backends.
    let own = std::env::current_exe().unwrap();
    let child = std::process::Command::new(own).arg("child").output().unwrap();
    println!("{}success: {}", String::from_utf8(child.stdout).unwrap(), child.status.success());
}
