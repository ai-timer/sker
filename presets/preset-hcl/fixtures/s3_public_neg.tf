resource "aws_s3_bucket" "b" {
  bucket = "my-private-bucket"
  acl    = "private"
}
