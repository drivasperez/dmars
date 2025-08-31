/// Trait for displaying code given a source string.
/// Similar to `std::fmt::Display`, but with access to the underlying source code,
/// allowing for more detailed formatting and highlighting.
///
pub trait Show {
    fn show(&self, f: &mut std::fmt::Formatter<'_>, source: &str) -> std::fmt::Result;

    /// Convenience method to format as a string
    fn show_string(&self, source: &str) -> String {
        struct ShowWrapper<'a, T: Show + ?Sized>(&'a T, &'a str);
        
        impl<'a, T: Show + ?Sized> std::fmt::Display for ShowWrapper<'a, T> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.show(f, self.1)
            }
        }
        
        format!("{}", ShowWrapper(self, source))
    }
}
